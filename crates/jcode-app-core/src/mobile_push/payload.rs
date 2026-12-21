// Purpose: Build mobile push payloads whose headline carries origin, repository, status, todo progress and run time ahead of a bounded result body.
// Invariants: Keep titles and bodies within their character budgets, turn a trailing question into needs-input, and fold turn ids into the JavaScript-safe integer range.
// Outbound module/file tree:
// crates/jcode-app-core/src/mobile_push/payload.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
use super::*;

pub(super) const BODY_MAX_CHARS: usize = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PushKind {
    TurnDone,
    TurnError,
    NeedsInput,
    Wake,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PushPayload {
    pub kind: PushKind,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    /// The deployed API maps `session_name` directly to the APNs subtitle.
    #[serde(rename = "session_name", skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    /// Where the session runs: `Cloud` or this machine's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Repository (or directory) the session works in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// How long the turn that triggered this push ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
}

/// The host and repository are metadata only, not part of the alert text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushLabels {
    pub origin: Option<String>,
    pub repo: Option<String>,
    pub elapsed: Option<Duration>,
    pub todos: Option<crate::agents_status::TodoProgress>,
    pub prompt: Option<String>,
}

impl PushLabels {
    /// Labels for a live session. `working_dir` falls back to the saved
    /// session's directory when the caller does not have it at hand.
    pub fn for_session(
        session_id: &str,
        working_dir: Option<&str>,
        elapsed: Option<Duration>,
    ) -> Self {
        if cfg!(test) {
            return Self::default();
        }
        let saved;
        let dir = match working_dir {
            Some(dir) => Some(dir),
            None => {
                saved = lookup_session_working_dir(session_id);
                saved.as_deref()
            }
        };
        Self {
            origin: Some(origin_label().to_string()),
            repo: dir.and_then(|dir| repo_label(std::path::Path::new(dir))),
            elapsed,
            prompt: None,
            todos: match crate::todo::load_todos(session_id) {
                Ok(items) => crate::agents_status::TodoProgress::from_items(&items),
                Err(_) => None,
            },
        }
    }
}

/// Name of the repository containing `dir`, else the directory's own name.
/// The home directory and filesystem root identify nothing, so they are
/// left unlabeled.
pub(super) fn repo_label(dir: &std::path::Path) -> Option<String> {
    let home = jcode_env::home_dir();
    let root = dir
        .ancestors()
        .take_while(|p| Some(*p) != home.as_deref())
        .find(|p| p.join(".git").exists())
        .unwrap_or(dir);
    if Some(root) == home.as_deref() {
        return None;
    }
    let name = root.file_name()?.to_string_lossy();
    let name = name.trim();
    (!name.is_empty()).then(|| truncate_chars(name, LABEL_MAX_CHARS))
}

fn lookup_session_working_dir(session_id: &str) -> Option<String> {
    if session_id.is_empty() {
        return None;
    }
    match crate::session::Session::load_startup_stub(session_id) {
        Ok(session) => session.working_dir,
        Err(error) => {
            crate::logging::info(&format!(
                "Push session directory unavailable for {session_id}: {error}"
            ));
            None
        }
    }
}

pub fn build_payload(
    kind: PushKind,
    session_id: &str,
    session_title: Option<&str>,
    body: &str,
    turn_id: Option<u64>,
) -> PushPayload {
    build_payload_with(
        kind,
        session_id,
        session_title,
        body,
        turn_id,
        &PushLabels::for_session(session_id, None, None),
    )
}

pub fn build_payload_with(
    kind: PushKind,
    session_id: &str,
    session_title: Option<&str>,
    body: &str,
    turn_id: Option<u64>,
    labels: &PushLabels,
) -> PushPayload {
    let title = session_title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(plain_inline)
        .or_else(|| lookup_session_title(session_id));
    // An answer that ends by asking the user something is waiting on them.
    let (kind, summary) = match kind {
        PushKind::TurnDone => match trailing_question(body) {
            Some(question) => (PushKind::NeedsInput, question),
            None => (kind, summarize_answer(body)),
        },
        PushKind::NeedsInput => (
            kind,
            trailing_question(body).unwrap_or_else(|| summarize_answer(body)),
        ),
        PushKind::TurnError => (kind, summarize_error(body)),
        PushKind::Wake => (kind, summarize_wake(body)),
    };
    let collapsed = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if collapsed.is_empty() {
        match kind {
            PushKind::TurnDone => "Turn finished".to_string(),
            PushKind::TurnError => "Turn failed".to_string(),
            PushKind::NeedsInput => "Waiting for your input".to_string(),
            PushKind::Wake => "Session update".to_string(),
        }
    } else {
        truncate_words(&collapsed, BODY_MAX_CHARS)
    };
    let duration_secs = labels.elapsed.map(|elapsed| elapsed.as_secs());
    let clean_label = |label: &Option<String>| {
        label
            .as_deref()
            .map(|l| {
                let normalized = plain_inline(l)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                truncate_chars(&normalized, LABEL_MAX_CHARS)
            })
            .filter(|l| !l.is_empty())
    };
    let origin = clean_label(&labels.origin);
    let repo = clean_label(&labels.repo);
    let title = notification::title(title.as_deref().unwrap_or(""), duration_secs);
    let subtitle = if kind == PushKind::Wake {
        None
    } else {
        notification::subtitle(
            labels.todos.map(|p| (p.done, p.total)),
            labels.prompt.as_deref().unwrap_or(""),
        )
    };
    PushPayload {
        kind,
        session_id: session_id.to_string(),
        session_title: Some(title),
        subtitle,
        body,
        // Message ids are random u64s. JSON numbers above 2^53 lose precision
        // in JavaScript and the API rejects them, so fold into the safe range.
        turn_id: turn_id.map(|id| id & JS_SAFE_INT_MASK),
        origin,
        repo,
        duration_secs,
    }
}

const JS_SAFE_INT_MASK: u64 = (1 << 53) - 1;

fn lookup_session_title(session_id: &str) -> Option<String> {
    if cfg!(test) || session_id.is_empty() {
        return None;
    }
    crate::process_title::terminal_display_title_for_id(session_id)
        .map(|t| plain_inline(t.trim()))
        .filter(|t| !t.is_empty())
}
