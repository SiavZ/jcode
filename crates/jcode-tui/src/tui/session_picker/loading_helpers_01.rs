// Purpose: Keep loading helpers in bounded source units.


pub fn load_sessions_grouped() -> Result<(Vec<ServerGroup>, Vec<SessionInfo>)> {
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    let scan_limit = session_scan_limit();
    // An explicit picker refresh must see newly closed/created sessions even
    // when another scan populated the five-second in-process cache recently.
    let all_sessions = load_sessions_inner(true)?;
    let servers = load_servers();

    let mut session_to_server: HashMap<String, &ServerInfo> = HashMap::new();
    for server in &servers {
        for session_name in &server.sessions {
            session_to_server.insert(session_name.clone(), server);
        }
    }

    let mut server_sessions: HashMap<String, Vec<SessionInfo>> = HashMap::new();
    let mut cloud_sessions: HashMap<String, Vec<SessionInfo>> = HashMap::new();
    let mut orphan_sessions: Vec<SessionInfo> = Vec::new();

    for mut session in all_sessions {
        // Remote ownership wins over a stale entry in the local live registry.
        if session.server_icon.as_deref() == Some("☁")
            && let Some(name) = session.server_name.clone()
        {
            cloud_sessions.entry(name).or_default().push(session);
            continue;
        }
        if let Some(server) = session_to_server.get(&session.short_name) {
            session.server_name = Some(server.name.clone());
            session.server_icon = Some(server.icon.clone());
            server_sessions
                .entry(server.id.clone())
                .or_default()
                .push(session);
        } else {
            orphan_sessions.push(session);
        }
    }

    let mut groups: Vec<ServerGroup> = servers
        .iter()
        .map(|server| {
            let sessions = std::mem::take(server_sessions.entry(server.id.clone()).or_default());
            ServerGroup {
                name: server.name.clone(),
                icon: server.icon.clone(),
                version: server.version.clone(),
                git_hash: server.git_hash.clone(),
                is_running: true,
                sessions,
            }
        })
        .collect();

    groups.extend(
        cloud_sessions
            .into_iter()
            .map(|(name, sessions)| ServerGroup {
                name,
                icon: "☁".to_string(),
                version: String::new(),
                git_hash: String::new(),
                // The lease records ownership, not whether the remote daemon is live.
                is_running: false,
                sessions,
            }),
    );

    groups.sort_by(|a, b| {
        let a_latest = a.sessions.iter().map(|s| s.last_message_time).max();
        let b_latest = b.sessions.iter().map(|s| s.last_message_time).max();
        b_latest.cmp(&a_latest)
    });

    write_grouped_session_list_disk_cache(&sessions_dir, scan_limit, &groups, &orphan_sessions);

    Ok((groups, orphan_sessions))
}


/// Load only the sessions for a single external CLI (Codex or Claude Code),
/// returned as orphan [`SessionInfo`] grouped output compatible with
/// `SessionPicker::new_grouped`.
///
/// Kept as a focused test helper for the external transcript importers.
#[cfg(test)]
pub(crate) fn load_external_cli_sessions_grouped(
    cli: crate::tui::app::onboarding_flow::ExternalCli,
) -> (Vec<ServerGroup>, Vec<SessionInfo>) {
    use crate::tui::app::onboarding_flow::ExternalCli;
    let scan_limit = session_scan_limit();
    let sessions = match cli {
        ExternalCli::Codex => load_external_codex_sessions(scan_limit),
        ExternalCli::ClaudeCode => load_external_claude_code_sessions(scan_limit),
        ExternalCli::Pi => load_external_pi_sessions(scan_limit),
        ExternalCli::OpenCode => load_external_opencode_sessions(scan_limit),
        ExternalCli::Cursor => load_external_cursor_sessions(scan_limit),
    };
    (Vec::new(), sessions)
}
