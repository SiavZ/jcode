//! Purpose: Own Agent-registered session tool ceilings, immutable grants and restrictive SDK overlay composition.
//! Invariants: Denies compose by union, grants only attenuate, stale owners cannot clear successors, and deferred MCP identities face every ceiling including the grant.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/tool/policy/session.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/name_policy.rs
//! ├── crates/jcode-app-core/src/tool/policy/inherited_policy_tests.rs
//! ├── crates/jcode-app-core/src/tool/sdk.rs
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/tool/policy/session.rs
//! ├── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
//! ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
//! ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
//! ├── crates/jcode-app-core/src/tool/codemode_tests.rs
//! ├── crates/jcode-app-core/src/tool/creation_policy_tests.rs
//! ├── crates/jcode-app-core/src/tool/mcp/discovery.rs
//! ├── crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
//! ├── crates/jcode-app-core/src/tool/policy/approval.rs
//! ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
//! ├── crates/jcode-app-core/src/tool/policy/grant_store.rs
//! ├── crates/jcode-app-core/src/tool/policy/grant_store_tests.rs
//! ├── crates/jcode-app-core/src/tool/policy/inherited_policy_tests.rs
//! ├── crates/jcode-app-core/src/tool/policy/mod.rs
//! ├── crates/jcode-app-core/src/tool/registry_catalog.rs
//! ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
//! ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
//! ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
//! ├── crates/jcode-app-core/src/tool/tests/sdk.rs
//! ├── crates/jcode-app-core/src/tool/tests_part_01.rs
//! └── crates/jcode-app-core/src/tool/tests_part_02.rs
use super::super::*;

/// Immutable in-memory tool ceiling. This is not a persisted approval or sandbox.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PolicyGrant {
    allowed_tools: Option<HashSet<String>>,
    denied_tools: HashSet<String>,
}

impl PolicyGrant {
    pub(crate) fn new(
        allowed_tools: Option<HashSet<String>>,
        denied_tools: HashSet<String>,
    ) -> Self {
        Self {
            allowed_tools,
            denied_tools,
        }
    }

    pub(crate) fn attenuate(&self, requested: &PolicyGrant) -> PolicyGrant {
        let allowed_tools = match (&self.allowed_tools, &requested.allowed_tools) {
            // Not a filter through tool_name_is_allowed: that lets a broad `mcp`
            // on one side survive and re-admit MCP tools the other side excluded.
            (Some(parent), Some(child)) => Some(name_policy::intersect_allowed(parent, child)),
            (Some(parent), None) => Some(parent.clone()),
            (None, Some(child)) => Some(child.clone()),
            (None, None) => None,
        };
        let mut denied_tools = self.denied_tools.clone();
        denied_tools.extend(requested.denied_tools.iter().cloned());
        PolicyGrant {
            allowed_tools,
            denied_tools,
        }
    }

    pub(super) fn allows(&self, name: &str) -> bool {
        self.allowed_tools
            .as_ref()
            .is_none_or(|allowed| tool_name_is_allowed(allowed, name))
            && !tool_name_is_disabled(&self.denied_tools, name)
    }

    pub(super) fn is_restrictive(&self) -> bool {
        self.allowed_tools.is_some() || !self.denied_tools.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::tool) struct SessionToolPolicy {
    pub(in crate::tool) allowed_tools: Option<HashSet<String>>,
    pub(in crate::tool) disabled_tools: HashSet<String>,
    owner: Option<u64>,
    pub(in crate::tool) creation_ceiling: Option<HashSet<String>>,
    pub(in crate::tool) additional_allowlists: Vec<HashSet<String>>,
    pub(in crate::tool) revision: u64,
    pub(in crate::tool) grant: Option<PolicyGrant>,
}

impl SessionToolPolicy {
    /// Deferred MCP dispatch through a fixed surface. An allow on the surface
    /// or on any identity admits; a deny on any identity wins. Every ceiling,
    /// including the immutable grant, applies to the underlying identity.
    pub(in crate::tool) fn admits_mcp_identities<'a>(
        &self,
        names: impl Iterator<Item = &'a str> + Clone,
        surface: &str,
    ) -> bool {
        let allows = |list: &HashSet<String>| {
            list.contains(surface) || names.clone().any(|name| tool_name_is_allowed(list, name))
        };
        let denies =
            |list: &HashSet<String>| names.clone().any(|name| tool_name_is_disabled(list, name));
        self.allowed_tools.as_ref().is_none_or(allows)
            && self.additional_allowlists.iter().all(allows)
            && !denies(&self.disabled_tools)
            && self.grant.as_ref().is_none_or(|grant| {
                grant.allowed_tools.as_ref().is_none_or(allows) && !denies(&grant.denied_tools)
            })
    }

    /// Unified `mcp` actions. The management surface requires an exact `mcp`
    /// entry, so a per-server allow cannot grant connect/disconnect authority.
    pub(in crate::tool) fn admit_mcp_surface(&self, surface: &str) -> anyhow::Result<()> {
        let allows = |list: &HashSet<String>| {
            if surface == "mcp" {
                list.contains("mcp")
            } else {
                tool_name_is_allowed(list, surface)
            }
        };
        let grant = self.grant.as_ref();
        anyhow::ensure!(
            self.allowed_tools.as_ref().is_none_or(allows)
                && self.additional_allowlists.iter().all(allows)
                && grant.is_none_or(|grant| grant.allowed_tools.as_ref().is_none_or(allows)),
            "MCP action '{}' is not allowed",
            surface
        );
        anyhow::ensure!(
            !tool_name_is_disabled(&self.disabled_tools, surface)
                && grant.is_none_or(|grant| !tool_name_is_disabled(&grant.denied_tools, surface)),
            "MCP action '{}' is disabled",
            surface
        );
        Ok(())
    }
}

static POLICIES: LazyLock<StdRwLock<HashMap<String, SessionToolPolicy>>> =
    LazyLock::new(|| StdRwLock::new(HashMap::new()));
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);

/// Ownership token prevents a stale Agent from removing its successor policy.
pub(crate) struct SessionToolPolicyRegistration {
    session_id: String,
    owner: u64,
}

impl Drop for SessionToolPolicyRegistration {
    fn drop(&mut self) {
        let mut policies = POLICIES.write().unwrap_or_else(|e| e.into_inner());
        if policies
            .get(&self.session_id)
            .is_some_and(|p| p.owner == Some(self.owner))
        {
            // Preserve restrictive state after the live owner leaves. Reconnect
            // must explicitly register its persisted constraints before dispatch.
            if let Some(policy) = policies.get_mut(&self.session_id) {
                policy.owner = None;
                policy.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

pub(crate) fn register_session_tool_policy(
    session_id: &str,
    allowed_tools: Option<HashSet<String>>,
    disabled_tools: HashSet<String>,
) -> SessionToolPolicyRegistration {
    register_session_tool_policy_with_grant(session_id, allowed_tools, disabled_tools, None)
}

pub(crate) fn register_session_tool_policy_with_grant(
    session_id: &str,
    allowed_tools: Option<HashSet<String>>,
    disabled_tools: HashSet<String>,
    grant: Option<PolicyGrant>,
) -> SessionToolPolicyRegistration {
    let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
    let mut policies = POLICIES.write().unwrap_or_else(|e| e.into_inner());
    let creation_ceiling = policies
        .get(session_id)
        .and_then(|p| p.creation_ceiling.clone());
    let grant = match (
        policies.get(session_id).and_then(|p| p.grant.as_ref()),
        grant,
    ) {
        (Some(parent), Some(requested)) => Some(parent.attenuate(&requested)),
        (Some(parent), None) => Some(parent.clone()),
        (None, requested) => requested,
    };
    policies.insert(
        session_id.into(),
        SessionToolPolicy {
            allowed_tools,
            disabled_tools,
            owner: Some(owner),
            creation_ceiling,
            additional_allowlists: Vec::new(),
            revision: NEXT_REVISION.fetch_add(1, Ordering::Relaxed),
            grant,
        },
    );
    SessionToolPolicyRegistration {
        session_id: session_id.into(),
        owner,
    }
}

/// Capture the complete current names-only ceiling for a child. SDK filters
/// and immutable grants attenuate the same policy; no argument/path constraint
/// is converted into a tool-name grant here.
pub(crate) fn inherited_tool_restriction(
    session_id: &str,
) -> Option<crate::agent_profile::ToolNarrowing> {
    let policy = session_tool_policy(session_id)?;
    let mut ceiling = PolicyGrant::new(policy.allowed_tools, policy.disabled_tools);
    for allowed in policy.additional_allowlists {
        ceiling = ceiling.attenuate(&PolicyGrant::new(Some(allowed), HashSet::new()));
    }
    if let Some(grant) = policy.grant {
        ceiling = ceiling.attenuate(&grant);
    }
    let tools = ceiling.allowed_tools.map(|names| {
        let mut names = names.into_iter().collect::<Vec<_>>();
        names.sort();
        names
    });
    let mut disallowed_tools = ceiling.denied_tools.into_iter().collect::<Vec<_>>();
    disallowed_tools.sort();
    Some(crate::agent_profile::ToolNarrowing {
        tools,
        disallowed_tools,
    })
}

/// Apply a worker's persisted profile narrowing to a tool selection. It only
/// narrows: the allowlist is intersected and denied tools join the disabled set.
pub(crate) fn apply_tool_restriction(
    allowed: &mut Option<HashSet<String>>,
    disabled: &mut HashSet<String>,
    restriction: Option<&crate::agent_profile::ToolNarrowing>,
) {
    let Some(restriction) = restriction else {
        return;
    };
    if let Some(tools) = &restriction.tools {
        let narrow: HashSet<String> = tools.iter().cloned().collect();
        *allowed = Some(match allowed.take() {
            Some(base) => name_policy::intersect_allowed(&base, &narrow),
            None => narrow,
        });
    }
    disabled.extend(restriction.disallowed_tools.iter().cloned());
}

#[cfg(test)]
pub(crate) fn set_session_tool_policy(
    session_id: &str,
    allowed_tools: Option<HashSet<String>>,
    disabled_tools: HashSet<String>,
) {
    POLICIES.write().unwrap_or_else(|e| e.into_inner()).insert(
        session_id.into(),
        SessionToolPolicy {
            allowed_tools,
            disabled_tools,
            owner: None,
            creation_ceiling: None,
            additional_allowlists: Vec::new(),
            revision: NEXT_REVISION.fetch_add(1, Ordering::Relaxed),
            grant: None,
        },
    );
}

#[cfg(test)]
pub(crate) fn clear_session_tool_policy(session_id: &str) {
    POLICIES
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
}

pub(in crate::tool) fn session_tool_policy(session_id: &str) -> Option<SessionToolPolicy> {
    let mut policy = POLICIES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned();
    if let Some(config) = sdk::config(session_id) {
        let policy = policy.get_or_insert_with(SessionToolPolicy::default);
        if let Some(enabled) = config.enabled {
            // The owner's own callbacks pass its overlay, matching
            // Agent::validate_tool_allowed; base allowlist and grant still apply.
            let custom = config.custom.iter().map(|tool| tool.name.clone());
            policy
                .additional_allowlists
                .push(enabled.into_iter().chain(custom).collect());
        }
        policy.disabled_tools.extend(config.disabled);
    }
    policy
}

#[cfg(test)]
pub(crate) fn session_tool_policy_revision_for_test(session_id: &str) -> Option<u64> {
    POLICIES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .map(|policy| policy.revision)
}

#[cfg(test)]
pub(crate) fn session_tool_policy_allows_tool_for_test(
    session_id: &str,
    tool_name: &str,
) -> Option<bool> {
    session_tool_policy(session_id).map(|policy| {
        policy
            .allowed_tools
            .as_ref()
            .is_none_or(|list| tool_name_is_allowed(list, tool_name))
            && policy
                .additional_allowlists
                .iter()
                .all(|list| tool_name_is_allowed(list, tool_name))
            && !tool_name_is_disabled(&policy.disabled_tools, tool_name)
            && policy
                .grant
                .as_ref()
                .is_none_or(|grant| grant.allows(tool_name))
    })
}

#[cfg(test)]
#[path = "inherited_policy_tests.rs"]
mod inherited_tests;

/// Creation constraints attenuate the immutable grant and survive new owners.
pub(crate) fn install_creation_ceiling(session_id: &str, names: Option<&[String]>) {
    let Some(names) = names else { return };
    let mut policies = POLICIES.write().unwrap_or_else(|e| e.into_inner());
    let Some(policy) = policies.get_mut(session_id) else {
        return;
    };
    let requested: HashSet<String> = names.iter().cloned().collect();
    let ceiling = policy.creation_ceiling.as_ref().map_or_else(
        || requested.clone(),
        |prior| name_policy::intersect_allowed(prior, &requested),
    );
    let grant = PolicyGrant::new(Some(ceiling.clone()), HashSet::new());
    policy.grant = Some(
        policy
            .grant
            .as_ref()
            .map_or_else(|| grant.clone(), |prior| prior.attenuate(&grant)),
    );
    policy.creation_ceiling = Some(ceiling);
    policy.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn creation_allows(session_id: &str, name: &str) -> bool {
    session_tool_policy(session_id)
        .and_then(|p| p.creation_ceiling)
        .is_none_or(|names| tool_name_is_allowed(&names, name) && !sdk::custom(session_id, name))
}

pub(crate) fn restrict_swarm_child(parent: &str, child: &str) -> Result<()> {
    let Some(restriction) = inherited_tool_restriction(parent) else {
        return Ok(());
    };
    let mut policies = POLICIES.write().unwrap_or_else(|e| e.into_inner());
    let dest = policies
        .get_mut(child)
        .ok_or_else(|| anyhow::anyhow!("missing worker policy"))?;
    apply_tool_restriction(
        &mut dest.allowed_tools,
        &mut dest.disabled_tools,
        Some(&restriction),
    );
    let requested = PolicyGrant::new(dest.allowed_tools.clone(), dest.disabled_tools.clone());
    dest.grant = Some(
        dest.grant
            .as_ref()
            .map_or_else(|| requested.clone(), |prior| prior.attenuate(&requested)),
    );
    dest.creation_ceiling = dest.allowed_tools.clone();
    dest.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}
