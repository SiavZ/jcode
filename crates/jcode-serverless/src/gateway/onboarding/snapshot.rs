// Purpose: Build the operator view of one tenant from its ledger, or from its checkpoints when no ledger exists.
// Invariants: Ambiguous history stays unknown. Old ledger text is redacted on read and the files are never changed.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/onboarding/snapshot.rs
// ├── crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

const MAX_CHECKPOINT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECONSTRUCTED: usize = 12;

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
                            "Onboarding checkpoint read unavailable: {error}"
                        ));
                    }
                    None
                },
                Some,
            )?)
            .map_or_else(
                |error| {
                    crate::gateway::oplog::log(format!("Onboarding checkpoint malformed: {error}"));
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

pub(in crate::gateway) fn snapshot_tenant(
    tenant_id: &str,
    tenant_dir: &Path,
) -> TenantOnboardingSnapshot {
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
