// Purpose: Resolve working directories, profiles, terminal environment and creation overrides for subscribe requests.
// Invariants: Prefer the live target root and apply creation-only overrides only to new sessions.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_subscribe_context.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_subscribe_context.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// └── crates/jcode-app-core/src/server/client_target_attach_tests.rs
use super::*;

pub(super) fn required_subscribe_working_dir(
    working_dir: Option<&str>,
) -> std::result::Result<&str, String> {
    let working_dir = working_dir
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .ok_or_else(|| "Subscribe requires the client's working directory".to_string())?;
    if !Path::new(working_dir).is_absolute() {
        return Err("Subscribe working_dir must be an absolute path".to_string());
    }
    Ok(working_dir)
}

pub(super) fn initial_subscribe_working_dir(
    request: &Request,
) -> std::result::Result<String, String> {
    match request {
        Request::Subscribe {
            working_dir,
            continue_on_disconnect,
            ..
        } => validated_subscribe_working_dir(working_dir.as_deref(), *continue_on_disconnect)
            .map(str::to_string),
        _ => Err(
            "Client must Subscribe with a working_dir before sending stateful requests".to_string(),
        ),
    }
}

/// A reattachment names an existing session, not a new client working directory.
/// Resolve an omitted cwd before provisional initialization, never from the
/// daemon/bridge process cwd. Idle empty sessions may exist only in memory.
pub(super) async fn resolve_target_subscribe_working_dir(
    request: &mut Request,
    sessions: &SessionAgents,
    members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> std::result::Result<(), String> {
    let Request::Subscribe {
        working_dir,
        target_session_id,
        require_live,
        ..
    } = request
    else {
        return Ok(());
    };
    let Some(target) = target_session_id else {
        if *require_live {
            return Err("Unknown session: require_live needs a target_session_id".to_string());
        }
        return Ok(());
    };
    if working_dir.is_some() && !*require_live {
        return Ok(());
    }
    let live = sessions.read().await.get(target).cloned();
    let resolved = if let Some(live) = live {
        if working_dir.is_some() {
            return Ok(());
        }
        // Contention is expected during a turn, not a failed session lookup.
        let idle_cwd = match live.try_lock() {
            Ok(agent) => agent.working_dir().map(str::to_string),
            Err(_) => None,
        };
        // A generating Agent owns its mutex. The member records the same
        // session root, so attaching must not wait for the model turn.
        let recorded_cwd = match idle_cwd {
            Some(cwd) => Some(cwd),
            None => members
                .read()
                .await
                .get(target)
                .and_then(|member| member.working_dir.as_ref())
                .map(|path| path.to_string_lossy().into_owned()),
        };
        // Another client may still be restoring the session: its agent is held
        // and the member has no directory yet, but the saved session does.
        recorded_cwd.or_else(|| {
            match crate::server::run_blocking_io(|| {
                crate::session::Session::load_startup_stub(target)
            }) {
                Ok(session) => session.working_dir,
                Err(error) => {
                    crate::logging::warn(&format!(
                        "No saved directory for session {target}: {error}"
                    ));
                    None
                }
            }
        })
    } else if *require_live {
        return Err(super::super::client_session::not_live_message(target));
    } else {
        let session = crate::server::run_blocking_io(|| {
            crate::session::Session::load_startup_stub(target)
        })
        .map_err(|error| {
            format!("Unknown session '{target}' or session could not be loaded for attachment: {error:#}")
        })?;
        session.working_dir
    };
    *working_dir = Some(resolved.ok_or_else(|| {
        format!("Unknown session '{target}' or session has no working directory")
    })?);
    Ok(())
}

pub(super) fn validated_subscribe_working_dir(
    working_dir: Option<&str>,
    remote_continuation: bool,
) -> std::result::Result<&str, String> {
    let working_dir = required_subscribe_working_dir(working_dir)?;
    if remote_continuation && !Path::new(working_dir).is_dir() {
        return Err(format!(
            "Remote working directory must exist and be a directory on the server: {working_dir}"
        ));
    }
    Ok(working_dir)
}

pub(super) fn new_session_system_prompt<'a>(
    provisional_session: bool,
    target_session_id: Option<&str>,
    system_prompt: Option<&'a str>,
) -> Option<&'a str> {
    if provisional_session && target_session_id.is_none() {
        system_prompt
    } else {
        None
    }
}

pub(super) fn initial_subscribe_terminal_env(request: &Request) -> Vec<(String, String)> {
    match request {
        Request::Subscribe { terminal_env, .. } => terminal_env.clone(),
        _ => Vec::new(),
    }
}

pub(super) fn new_session_agent_profile(
    provisional_session: bool,
    target_session_id: Option<&str>,
    agent_profile_name: Option<&str>,
    working_dir: &str,
) -> anyhow::Result<Option<crate::agent_profile::AgentProfile>> {
    let Some(name) = agent_profile_name else {
        return Ok(None);
    };
    if !provisional_session || target_session_id.is_some() {
        anyhow::bail!(
            "Agent profiles can only be selected when creating a new session, not when resuming or attaching"
        );
    }
    crate::agent_profile::load(name, Path::new(working_dir)).map(Some)
}

pub(super) async fn apply_creation_overrides(
    agent: &Mutex<Agent>,
    provisional: bool,
    target: Option<&str>,
    tool_allowlist: Option<Vec<String>>,
    prompt: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(names) = tool_allowlist {
        anyhow::ensure!(
            provisional && target.is_none(),
            "Tool restrictions require a fresh session"
        );
        agent.lock().await.set_creation_tool_allowlist(names)?;
    }
    if let Some(prompt) = new_session_system_prompt(provisional, target, prompt) {
        agent.lock().await.set_system_prompt(prompt);
    }
    Ok(())
}

#[cfg(test)]
mod agent_profile_tests {
    use super::*;

    #[test]
    fn profile_selection_is_creation_only() {
        for (provisional, target) in [
            (false, None),
            (true, Some("existing")),
            (false, Some("existing")),
        ] {
            let error =
                new_session_agent_profile(provisional, target, Some("reviewer"), "/").unwrap_err();
            assert!(error.to_string().contains("only be selected when creating"));
            assert!(
                new_session_agent_profile(provisional, target, None, "/")
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn creation_loads_from_server_workspace_and_rejects_paths() {
        let _lock = crate::storage::lock_test_env();
        let workspace = tempfile::tempdir().unwrap();
        let profiles = workspace.path().join(".jcode/agents");
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::write(profiles.join("reviewer.md"), "Review with care.\n").unwrap();
        let profile = new_session_agent_profile(
            true,
            None,
            Some("reviewer"),
            workspace.path().to_str().unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(profile.name, "reviewer");
        assert_eq!(profile.instructions, "Review with care.\n");
        for name in ["../reviewer", "/reviewer.md", "", "missing-profile-728199"] {
            assert!(
                new_session_agent_profile(
                    true,
                    None,
                    Some(name),
                    workspace.path().to_str().unwrap()
                )
                .is_err()
            );
        }
    }
}
