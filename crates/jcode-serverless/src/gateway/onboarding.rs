// Purpose: Record bounded onboarding events and reconstruct early activity from tenant files.
// Invariants: Classify sessions at first submission, leave ambiguous history unknown and keep diagnostic failures nonfatal.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/onboarding_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway/onboarding_part_01.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/exchange.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/onboarding_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway/onboarding_part_01.rs
// └── crates/jcode-serverless/src/gateway/turns.rs
//! Per-tenant onboarding ledger: what happened between a user's first login and
//! their first completed turn.
//!
//! The ground truth for "has this tenant ever completed a turn" is the durable
//! transcript store: `sessions/<id>.json` is written only after a successful
//! turn (see `turns::store_result`), while `*.checkpoint.json` is written at
//! every submission. That invariant holds for every gateway generation, so a
//! session is classified as onboarding exactly when the tenant had no
//! transcript at the session's first submission. Sessions that predate this
//! ledger are classified only when the disk proves it (the tenant still has no
//! transcript, or it only ever had one session). Everything else is unknown,
//! never guessed.
//!
//! Admin-only diagnostics. Writes are best effort and never fail a turn.
use super::*;
use crate::TenantStore;
use std::collections::BTreeMap;
use std::path::Path;

const LEDGER: &str = "onboarding.json";
const LOCK: &str = "onboarding.lock";
const MAX_EVENTS: usize = 80;
const MAX_SESSIONS: usize = 256;
const MAX_LEDGER_BYTES: u64 = 512 * 1024;
const MAX_CHECKPOINT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECONSTRUCTED: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OnboardingEvent {
    pub at_unix_s: u64,
    /// `grant`, `vault_import_failed`, `submitted`, `completed`, `failed`,
    /// `rejected`, or `no_reply` (reconstructed: submitted, never finished).
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TenantOnboardingSnapshot {
    pub tenant_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<ExperienceFeedback>,
    /// `not_started` (no submission yet), `stuck` (submitted, never completed
    /// a turn), or `completed`.
    pub state: String,
    /// When live tracking began. None when only reconstructed from disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked_since_unix_s: Option<u64>,
    /// Exact first completed turn, when observed by a tracking gateway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_completed_turn_unix_s: Option<u64>,
    /// Sessions proven to be onboarding sessions.
    pub onboarding_sessions: Vec<String>,
    /// Sessions proven not to be onboarding sessions.
    #[serde(default)]
    pub regular_sessions: Vec<String>,
    pub completed_sessions: usize,
    pub submitted_sessions: usize,
    /// True when `events` was rebuilt from checkpoints instead of recorded live.
    #[serde(default)]
    pub reconstructed: bool,
    pub events: Vec<OnboardingEvent>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Ledger {
    #[serde(default)]
    survey_sessions: Vec<String>,
    #[serde(default)]
    feedback_invited: Vec<String>,
    #[serde(default)]
    feedback: Option<ExperienceFeedback>,
    tracked_since_unix_s: u64,
    #[serde(default)]
    first_completed_turn_unix_s: Option<u64>,
    /// A completion happened that this ledger did not observe as the first.
    #[serde(default)]
    completion_untracked: bool,
    /// Session id -> onboarding verdict fixed at its first submission.
    #[serde(default)]
    sessions: BTreeMap<String, bool>,
    #[serde(default)]
    events: Vec<OnboardingEvent>,
}

#[derive(Default)]
struct SessionFiles {
    transcripts: Vec<String>,
    checkpoints: Vec<String>,
}

impl SessionFiles {
    fn observe(&mut self, name: &str) {
        if let Some(id) = name.strip_suffix(".checkpoint.json") {
            self.checkpoints.push(id.to_owned());
        } else if let Some(id) = name.strip_suffix(".json") {
            self.transcripts.push(id.to_owned());
        }
    }
}

fn session_files(tenant_dir: &Path) -> SessionFiles {
    let mut out = SessionFiles::default();
    let Ok(dir) = std::fs::read_dir(tenant_dir.join("sessions")) else {
        return out;
    };
    for entry in dir.take(10_000).flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        out.observe(name);
    }
    out
}

/// Hide credential-looking tokens users paste while confused during setup.
pub(super) fn redact(text: &str) -> String {
    const PREFIXES: [&str; 6] = ["jck_", "sk-", "sess-", "AIza", "ghp_", "xox"];
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let trimmed = word.trim_start_matches(|c: char| !c.is_alphanumeric());
        if word.len() >= 16 && PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
            let keep = word.len() - trimmed.len() + trimmed.find(['_', '-']).map_or(3, |i| i + 1);
            out.push_str(&word[..keep.min(word.len())]);
            out.push_str("<redacted>");
        } else {
            out.push_str(word);
        }
    }
    // Also cover other provider keys, quoted text and shell assignments.
    match jcode_provider_metadata::redact_key_tokens(&out) {
        std::borrow::Cow::Borrowed(_) => out,
        std::borrow::Cow::Owned(masked) => masked,
    }
}

fn preview(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = redact(&flat);
    if flat.chars().count() <= max {
        flat
    } else {
        let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

fn read_ledger(tenant_dir: &Path) -> Option<Ledger> {
    let path = tenant_dir.join(LEDGER);
    let meta = std::fs::symlink_metadata(&path).map_or_else(
        |error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                crate::gateway::oplog::log(format!("Onboarding metadata unavailable: {error}"));
            }
            None
        },
        Some,
    )?;
    if !meta.is_file() || meta.len() > MAX_LEDGER_BYTES {
        return None;
    }
    // Old ledgers predate some of the key prefixes. Redact the operator view
    // on read too, without modifying historical tenant data on disk.
    let mut ledger: Ledger = serde_json::from_slice(&std::fs::read(path).map_or_else(
        |error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                crate::gateway::oplog::log(format!("Onboarding ledger read unavailable: {error}"));
            }
            None
        },
        Some,
    )?)
    .map_or_else(
        |error| {
            crate::gateway::oplog::log(format!("Onboarding ledger malformed: {error}"));
            None
        },
        Some,
    )?;
    for event in &mut ledger.events {
        event.detail = redact(&event.detail);
    }
    if let Some(feedback) = &mut ledger.feedback {
        feedback.comment = redact(&feedback.comment);
    }
    Some(ledger)
}

fn missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn scoped_ledger(store: &TenantStore) -> Result<Option<Ledger>> {
    use std::io::Read;
    let file = match store.scoped_reader(LEDGER) {
        Ok(file) => file,
        Err(e) if missing(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MAX_LEDGER_BYTES + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_LEDGER_BYTES,
        "oversized onboarding ledger"
    );
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn scoped_sessions(store: &TenantStore) -> Result<SessionFiles> {
    #[cfg(unix)]
    if !store.tenant_id().is_local() {
        let dir = match store.open_sessions_dir() {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SessionFiles::default());
            }
            Err(e) => return Err(e.into()),
        };
        let mut out = SessionFiles::default();
        for entry in rustix::fs::Dir::read_from(&dir)?.take(10_002) {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            out.observe(name);
        }
        return Ok(out);
    }
    Ok(session_files(store.root()))
}

/// Read-modify-write under a file lock shared by every gateway generation.
fn update(store: &TenantStore, op: impl FnOnce(&mut Ledger, &SessionFiles)) -> Result<()> {
    let lock = store.scoped_lock_file(LOCK)?;
    lock.lock()?;
    let files = scoped_sessions(store)?;
    let mut ledger = scoped_ledger(store)?.unwrap_or_else(|| Ledger {
        tracked_since_unix_s: now_unix_s(),
        ..Ledger::default()
    });
    op(&mut ledger, &files);
    if ledger.events.len() > MAX_EVENTS {
        // Keep the first contact and the most recent history.
        let excess = ledger.events.len() - MAX_EVENTS;
        ledger.events.drain(1..1 + excess);
    }
    while ledger.sessions.len() > MAX_SESSIONS {
        let Some(first) = ledger.sessions.keys().next().cloned() else {
            break;
        };
        ledger.sessions.remove(&first);
    }
    store.replace_scoped(LEDGER, &serde_json::to_vec(&ledger)?)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperienceFeedback {
    pub rating: Option<u8>,
    #[serde(default)]
    pub comment: String,
}

// The TUI counts visible user prompts, not provider calls or tool rounds.
// Claim once under the cross-process lock even if several clients are attached.
pub(super) fn claim_invitation(store: &TenantStore, session: &str) -> Result<bool> {
    let eligible = |ledger: &Ledger| {
        ledger.feedback.is_none()
            && ledger.survey_sessions.iter().any(|s| s == session)
            && !ledger.feedback_invited.iter().any(|s| s == session)
    };
    if !scoped_ledger(store)?.as_ref().is_some_and(eligible) {
        return Ok(false);
    }
    let mut claimed = false;
    update(store, |ledger, _| {
        if eligible(ledger) {
            ledger.feedback_invited.push(session.to_owned());
            claimed = true;
        }
    })?;
    Ok(claimed)
}

/// Only the authenticated runtime's tool can write the account-linked response.
pub fn submit_feedback(store: &TenantStore, mut feedback: ExperienceFeedback) -> Result<()> {
    anyhow::ensure!(
        feedback.rating.is_none_or(|r| (1..=5).contains(&r)),
        "Invalid rating"
    );
    feedback
        .comment
        .retain(|c| !c.is_control() || c.is_whitespace());
    feedback.comment = preview(&feedback.comment, 1800);
    anyhow::ensure!(!feedback.comment.is_empty(), "Empty feedback");
    update(store, |ledger, _| ledger.feedback = Some(feedback))
}

fn log_err(result: Result<()>) {
    if let Err(error) = result {
        crate::gateway::oplog::log(format!("gateway onboarding ledger write failed: {error:#}"));
    }
}

/// Record an event that only matters while the tenant has never completed a
/// turn. No-op afterwards, so steady-state traffic never touches the ledger.
pub(super) fn record_event(store: &TenantStore, kind: &str, session: Option<&str>, detail: &str) {
    if scoped_sessions(store).is_ok_and(|s| !s.transcripts.is_empty()) {
        return;
    }
    log_err(update(store, |ledger, files| {
        if files.transcripts.is_empty() {
            ledger.events.push(OnboardingEvent {
                at_unix_s: now_unix_s(),
                kind: kind.to_owned(),
                session_id: session.map(str::to_owned),
                detail: preview(detail, 300),
            });
        }
    }));
}

/// Call before the turn checkpoint is written so a session's first submission
/// is observable. Fixes the session's onboarding verdict exactly once.
pub(super) fn record_submission(store: &TenantStore, session: &str, provider: &str, prompt: &str) {
    let Ok(files) = scoped_sessions(store) else {
        return;
    };
    let first_submission = !files.checkpoints.iter().any(|s| s == session)
        && !files.transcripts.iter().any(|s| s == session);
    let onboarding = files.transcripts.is_empty();
    if !first_submission && !onboarding {
        return;
    }
    log_err(update(store, |ledger, files| {
        let onboarding = files.transcripts.is_empty();
        if first_submission {
            // Never treat an existing tenant's next session as their first after an upgrade.
            if ledger.survey_sessions.len() < 2
                && !ledger.sessions.contains_key(session)
                && (!ledger.survey_sessions.is_empty()
                    || (ledger.sessions.is_empty()
                        && files.transcripts.is_empty()
                        && files.checkpoints.is_empty()))
            {
                ledger.survey_sessions.push(session.to_owned());
            }
            ledger
                .sessions
                .entry(session.to_owned())
                .or_insert(onboarding);
        }
        if onboarding {
            ledger.events.push(OnboardingEvent {
                at_unix_s: now_unix_s(),
                kind: "submitted".into(),
                session_id: Some(session.to_owned()),
                detail: format!("{provider} · {}", preview(prompt, 160)),
            });
        }
    }));
}

/// Record a turn outcome. `session_turn` is the 1-based completed-turn count
/// for this session on success.
pub(super) fn record_outcome(
    store: &TenantStore,
    session: &str,
    status: &str,
    detail: &str,
    latency_ms: u64,
    session_turn: Option<u64>,
) {
    let ok = status.starts_with("200");
    if ok {
        let Ok(files) = scoped_sessions(store) else {
            return;
        };
        let exact_first = session_turn == Some(1)
            && files.transcripts.len() == 1
            && files.transcripts[0] == session;
        let Ok(Some(ledger)) = scoped_ledger(store) else {
            if exact_first {
                log_err(update(store, |l, _| {
                    mark_completed(l, session, latency_ms, true)
                }));
            }
            return;
        };
        if ledger.first_completed_turn_unix_s.is_none() && !ledger.completion_untracked {
            log_err(update(store, |l, _| {
                mark_completed(l, session, latency_ms, exact_first)
            }));
        }
        return;
    }
    record_event(
        store,
        "failed",
        Some(session),
        &format!("{status}: {detail} ({}s)", latency_ms / 1000),
    );
}

fn mark_completed(ledger: &mut Ledger, session: &str, latency_ms: u64, exact: bool) {
    if ledger.first_completed_turn_unix_s.is_some() || ledger.completion_untracked {
        return;
    }
    if exact {
        ledger.first_completed_turn_unix_s = Some(now_unix_s());
        ledger.events.push(OnboardingEvent {
            at_unix_s: now_unix_s(),
            kind: "completed".into(),
            session_id: Some(session.to_owned()),
            detail: format!("first completed turn ({}s)", latency_ms / 1000),
        });
    } else {
        ledger.completion_untracked = true;
    }
}

#[derive(serde::Deserialize)]
struct CheckpointPreview {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    provider: String,
    #[serde(default, alias = "unfinished")]
    in_flight: bool,
    #[serde(default)]
    updated_at_unix_s: u64,
}

fn reconstruct(tenant_dir: &Path, checkpoints: &[String]) -> Vec<OnboardingEvent> {
    let mut rows: Vec<(String, CheckpointPreview)> = checkpoints
        .iter()
        .filter_map(|id| {
            let path = tenant_dir
                .join("sessions")
                .join(format!("{id}.checkpoint.json"));
            let meta = std::fs::symlink_metadata(&path).map_or_else(
                |error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        crate::gateway::oplog::log(format!(
                            "Onboarding metadata unavailable: {error}"
                        ));
                    }
                    None
                },
                Some,
            )?;
            if !meta.is_file() || meta.len() > MAX_CHECKPOINT_BYTES {
                return None;
            }
            let row = serde_json::from_slice(&std::fs::read(path).map_or_else(
                |error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        crate::gateway::oplog::log(format!(
                            "Onboarding ledger read unavailable: {error}"
                        ));
                    }
                    None
                },
                Some,
            )?)
            .map_or_else(
                |error| {
                    crate::gateway::oplog::log(format!("Onboarding ledger malformed: {error}"));
                    None
                },
                Some,
            )?;
            Some((id.clone(), row))
        })
        .collect();
    rows.sort_by_key(|(_, c)| std::cmp::Reverse(c.updated_at_unix_s));
    rows.truncate(MAX_RECONSTRUCTED);
    let mut events = Vec::new();
    for (id, c) in rows.into_iter().rev() {
        events.push(OnboardingEvent {
            at_unix_s: c.updated_at_unix_s,
            kind: "submitted".into(),
            session_id: Some(id.clone()),
            detail: format!("{} · {}", c.provider, preview(&c.prompt, 160)),
        });
        if c.in_flight {
            events.push(OnboardingEvent {
                at_unix_s: c.updated_at_unix_s,
                kind: "no_reply".into(),
                session_id: Some(id),
                detail: "turn never finished (no reply, no recorded error)".into(),
            });
        }
    }
    events
}

pub(super) fn snapshot_tenant(tenant_id: &str, tenant_dir: &Path) -> TenantOnboardingSnapshot {
    let files = session_files(tenant_dir);
    let ledger = read_ledger(tenant_dir);
    let mut submitted: Vec<String> = files.checkpoints.clone();
    for id in &files.transcripts {
        if !submitted.contains(id) {
            submitted.push(id.clone());
        }
    }
    submitted.sort();
    let never_completed = files.transcripts.is_empty();
    let mut onboarding = Vec::new();
    let mut regular = Vec::new();
    for id in &submitted {
        match ledger.as_ref().and_then(|l| l.sessions.get(id)) {
            Some(true) => onboarding.push(id.clone()),
            Some(false) => regular.push(id.clone()),
            // Legacy: provable only when no turn ever completed, or this was
            // the tenant's only session ever.
            None if never_completed || submitted.len() == 1 => onboarding.push(id.clone()),
            None => {}
        }
    }
    // Missing legacy ledgers have no observed events; reconstruction is handled below.
    let live_events = ledger.as_ref().map_or_else(Vec::new, |l| l.events.clone());
    let reconstructed = live_events.is_empty() && never_completed && !files.checkpoints.is_empty();
    let events = if reconstructed {
        reconstruct(tenant_dir, &files.checkpoints)
    } else {
        live_events
    };
    TenantOnboardingSnapshot {
        tenant_id: tenant_id.to_owned(),
        feedback: ledger.as_ref().and_then(|l| l.feedback.clone()),
        state: if !never_completed {
            "completed"
        } else if submitted.is_empty() {
            "not_started"
        } else {
            "stuck"
        }
        .into(),
        tracked_since_unix_s: ledger.as_ref().map(|l| l.tracked_since_unix_s),
        first_completed_turn_unix_s: ledger.as_ref().and_then(|l| l.first_completed_turn_unix_s),
        onboarding_sessions: onboarding,
        regular_sessions: regular,
        completed_sessions: files.transcripts.len(),
        submitted_sessions: submitted.len(),
        reconstructed,
        events,
    }
}

/// Background refreshed so status requests never block on tenant disk scans.
#[derive(Default)]
pub(super) struct OnboardingCache {
    attempted: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<Vec<TenantOnboardingSnapshot>>>,
    rows: Vec<TenantOnboardingSnapshot>,
}

impl OnboardingCache {}

#[path = "onboarding_helpers_01.rs"]
mod sampling;

include!("onboarding_part_01.rs");
