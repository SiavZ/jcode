// Purpose: Resolve Niri window metadata against client process trees, registrations and session titles.
// Invariants: Exclude noninteractive processes and handle clients disappearing during inspection.
// Outbound module/file tree:
// crates/jcode-voice/src/dictation/clients.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-voice/src/dictation/window.rs
// ├── external: anyhow [runtime]
// └── external: procfs [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/dictation/clients.rs
// ├── crates/jcode-voice/src/dictation.rs
// └── crates/jcode-voice/src/dictation_tests.rs
use super::window::NiriFocusedWindow;
use anyhow::{Context, Result};
use std::collections::{HashMap, VecDeque};
const CLIENT_TITLE_PREFIXES: &[&str] = &["jcode:d:", "jcode:c:"];

fn process_read<T>(result: std::io::Result<T>, pid: u32, field: &str) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        // Processes may exit between enumeration and inspection.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            jcode_base::logging::debug(&format!("Cannot inspect process {pid} {field}: {error}"));
            None
        }
    }
}

pub(super) fn process_exe_name(pid: u32) -> Option<String> {
    let exe = process_read(
        std::fs::read_link(format!("/proc/{pid}/exe")),
        pid,
        "executable",
    )?;
    let name = exe.file_name()?.to_string_lossy();
    Some(name.trim_end_matches(" (deleted)").to_string())
}

/// A running `jcode` TUI client, not a server or one-shot subcommand.
fn is_jcode_client_process(pid: u32) -> bool {
    if process_exe_name(pid).as_deref() != Some("jcode") {
        return false;
    }
    let Ok(bytes) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let args: Vec<String> = bytes
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .skip(1)
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect();
    // Flags only, or `--resume <id>`. Any subcommand is not an interactive client.
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if !arg.starts_with('-') {
            return false;
        }
        if matches!(
            arg.as_str(),
            "--resume" | "-r" | "--provider" | "--model" | "-m"
        ) {
            iter.next();
        }
    }
    true
}

pub(super) fn resolve_session_for_window(window: &NiriFocusedWindow) -> Option<String> {
    let children = match proc_children_map() {
        Ok(children) => Some(children),
        Err(error) => {
            jcode_base::logging::warn(&format!(
                "Cannot inspect foreground process tree, falling back to window title: {error:#}"
            ));
            None
        }
    };
    let mut tree = Vec::new();
    if let Some(children) = children.as_ref() {
        let mut queue = VecDeque::from([window.pid]);
        while let Some(pid) = queue.pop_front() {
            tree.push(pid);
            if let Some(next) = children.get(&pid) {
                queue.extend(next.iter().copied());
            }
        }
    }

    // Exact: a client in this window registered the session it shows.
    let registered: Vec<String> = tree
        .iter()
        .filter_map(|&pid| jcode_base::client_focus::registered_client_session(pid))
        .collect();
    if registered.len() == 1 {
        return registered.into_iter().next();
    }
    // One terminal process can host several windows (kitty single-instance),
    // so its tree may hold several clients. The focused window's client
    // records itself on FocusGained, so prefer the last-focused one of them.
    if registered.len() > 1
        && let Some(session) = pick_last_focused(&registered)
    {
        return Some(session);
    }

    if let Some(title) = window.title.as_deref()
        && let Some(session_id) = resolve_session_from_window_title(title)
    {
        return Some(session_id);
    }

    let candidates: Vec<ClientCandidate> = tree
        .iter()
        .filter_map(|&pid| inspect_client_process(pid))
        .collect();
    if !candidates.is_empty() {
        let selected = select_candidate(&candidates, window.title.as_deref())?;
        return resolve_candidate_session_id(&selected);
    }

    // A generic `jcode` client (no session in its title or argv) is running in
    // this window. The TUI records its session on focus, so the last-focused
    // session belongs to it.
    if tree.iter().any(|&pid| is_jcode_client_process(pid)) {
        return match jcode_base::client_focus::last_focused_session() {
            Ok(session) => session,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Cannot read last-focused CLI session: {error:#}"
                ));
                None
            }
        };
    }
    None
}

fn pick_last_focused(registered: &[String]) -> Option<String> {
    match jcode_base::client_focus::last_focused_session() {
        Ok(Some(session)) if registered.contains(&session) => Some(session),
        Ok(_) => None,
        Err(error) => {
            jcode_base::logging::warn(&format!("Cannot read last-focused CLI session: {error:#}"));
            None
        }
    }
}

fn resolve_session_from_window_title(title: &str) -> Option<String> {
    let short_name = extract_session_short_name_from_window_title(title)?;
    let mut matching: Vec<String> = jcode_base::storage::active_session_ids()
        .into_iter()
        .filter(|session_id| {
            jcode_base::id::extract_session_name(session_id)
                .map(|name| name.eq_ignore_ascii_case(&short_name))
                .unwrap_or(false)
        })
        .collect();
    matching.sort();
    matching.pop()
}

pub(super) fn extract_session_short_name_from_window_title(title: &str) -> Option<String> {
    let (_, rest) = title
        .split_once("jcode/")
        .or_else(|| title.split_once("jcode "))?;
    // The TUI appends live metrics after " · " (for example "· last ~18s").
    let rest = rest.split(" · ").next().unwrap_or(rest);
    let candidate = rest.split('[').next().unwrap_or(rest).trim();
    let token = candidate.split_whitespace().next_back()?;
    normalize_session_short_name(token)
}

pub(super) fn normalize_session_short_name(token: &str) -> Option<String> {
    let normalized = token
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .to_ascii_lowercase();
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClientCandidate {
    pub(super) pid: u32,
    pub(super) short_name: String,
    pub(super) session_id: Option<String>,
}

fn inspect_client_process(pid: u32) -> Option<ClientCandidate> {
    // Prefer the live client session marker over `/proc/<pid>/cmdline --resume`,
    // which goes stale as soon as a client switches sessions with `/resume` or `/new`.
    if let Some(session_id) = jcode_base::client_focus::registered_client_session(pid)
        .or_else(|| read_resumed_session_id(pid))
    {
        let short_name = jcode_base::id::extract_session_name(&session_id)
            .unwrap_or(session_id.as_str())
            .to_string();
        return Some(ClientCandidate {
            pid,
            short_name,
            session_id: Some(session_id),
        });
    }

    let comm = process_read(
        std::fs::read_to_string(format!("/proc/{pid}/comm")),
        pid,
        "command name",
    )?;
    let comm = comm.trim();
    let short_name = CLIENT_TITLE_PREFIXES
        .iter()
        .find_map(|prefix| comm.strip_prefix(prefix))?
        .trim()
        .to_string();
    if short_name.is_empty() {
        return None;
    }

    Some(ClientCandidate {
        pid,
        short_name,
        session_id: read_resumed_session_id(pid),
    })
}

pub(super) fn read_resumed_session_id(pid: u32) -> Option<String> {
    let bytes = process_read(
        std::fs::read(format!("/proc/{pid}/cmdline")),
        pid,
        "command arguments",
    )?;
    let args: Vec<String> = bytes
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect();
    for pair in args.windows(2) {
        if pair[0] == "--resume" && pair[1].starts_with("session_") {
            return Some(pair[1].clone());
        }
    }
    None
}

pub(super) fn select_candidate(
    candidates: &[ClientCandidate],
    title: Option<&str>,
) -> Option<ClientCandidate> {
    if candidates.len() == 1 {
        return candidates.first().cloned();
    }

    let title = title?.to_ascii_lowercase();
    candidates
        .iter()
        .find(|candidate| title.contains(&candidate.short_name.to_ascii_lowercase()))
        .cloned()
        .or_else(|| candidates.first().cloned())
}

fn resolve_candidate_session_id(candidate: &ClientCandidate) -> Option<String> {
    if let Some(session_id) = &candidate.session_id {
        return Some(session_id.clone());
    }

    let mut matching: Vec<String> = jcode_base::storage::active_session_ids()
        .into_iter()
        .filter(|session_id| {
            jcode_base::id::extract_session_name(session_id)
                .map(|name| name.eq_ignore_ascii_case(&candidate.short_name))
                .unwrap_or(false)
        })
        .collect();

    matching.sort();
    matching.pop()
}

fn proc_children_map() -> Result<HashMap<u32, Vec<u32>>> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let proc_dir = std::fs::read_dir("/proc").context("failed to read /proc")?;

    for entry in proc_dir {
        let entry = entry?;
        let file_name = entry.file_name();
        let Some(name) = file_name
            .to_str()
            .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()))
        else {
            continue;
        };
        let pid = match name.parse::<u32>() {
            Ok(pid) => pid,
            Err(error) => {
                jcode_base::logging::debug(&format!(
                    "Ignoring out-of-range process directory: {error}"
                ));
                continue;
            }
        };

        let status_path = entry.path().join("status");
        let Ok(status) = std::fs::read_to_string(status_path) else {
            continue;
        };
        let Some(ppid) = parse_ppid(&status) else {
            continue;
        };
        children.entry(ppid).or_default().push(pid);
    }

    Ok(children)
}

pub(super) fn parse_ppid(status: &str) -> Option<u32> {
    status.lines().find_map(|line| {
        let value = line.strip_prefix("PPid:")?;
        match value.trim().parse::<u32>() {
            Ok(ppid) => Some(ppid),
            Err(error) => {
                jcode_base::logging::debug(&format!("Cannot parse process parent PID: {error}"));
                None
            }
        }
    })
}
