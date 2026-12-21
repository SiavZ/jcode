// Purpose: Persist measured turn totals, bounded submission previews and served error summaries.
// Invariants: Keep totals unknown after gaps, require successive counts to accumulate usage and hide operator-only metadata from public status.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/backfill.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/stable_release.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/tests.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── external: unicode-general-category [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/backfill.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/stable_release.rs
// ├── crates/jcode-serverless/src/gateway/session_usage/tests.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// ├── crates/jcode-serverless/src/gateway/turn_types.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns/errors.rs
// └── crates/jcode-serverless/src/gateway/turns_tests.rs
//! Purpose: Completed-turn telemetry. Only the executor can supply usage. The compact
//! records live outside tenant storage and status never parses transcript bodies.
mod backfill;
mod stable_release;
use super::valid_session_id;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnUsage {
    /// Final native response only. Never carry it into a handoff or turn totals.
    #[serde(skip)]
    pub response_usage: Option<super::ResponseUsage>,
    /// Executor-only metadata, never serialized in a tenant-facing turn.
    #[serde(skip)]
    pub execution_env: Option<String>,
    #[serde(skip)]
    pub execution_env_local: Option<bool>,
    pub model: String,
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    pub api_cost_usd: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionErrorSnapshot {
    pub message: String,
    pub at_unix_s: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionUsageSnapshot {
    pub tenant_id: String,
    pub session_id: String,
    /// Most recent client-facing turn error. Admin only, retained across successes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<SessionErrorSnapshot>,
    /// Last named dispatch target observed online at a successful turn end.
    /// Admin only. Not an attachment inventory or proof a tool ran there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_env: Option<String>,
    /// Whether this target matched the submitting client when observed. Admin only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_env_local: Option<bool>,
    /// Admin-only accepted submissions, including turns that later failed.
    /// None when the complete submission history is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_count: Option<u64>,
    /// Latest accepted submission, independent of completed-turn telemetry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_prompt: Option<String>,
    /// Self-reported by the latest accepted turn. Absent for legacy clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_version: Option<String>,
    /// Self-reported submitting client OS, never inferred from the gateway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    /// Latest fresh official release observed at submission, never inferred later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_version_at_use: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_title: Option<String>,
    /// Provider route from the latest completion or historical checkpoint. Not a resolved model.
    pub provider: Option<String>,
    pub model: Option<String>,
    /// Cumulative measured tokens and API-equivalent cost for completed turns.
    /// A missing measurement anywhere in the session keeps that total unknown.
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    pub api_cost_usd: Option<f64>,
}

#[derive(Debug)]
pub(super) struct CompletedTurn {
    pub tenant: String,
    pub session: String,
    pub provider: String,
    pub count: usize,
    pub usage: Option<TurnUsage>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    // None for historical checkpoints, which do not attest to a turn count.
    count: Option<usize>,
    row: SessionUsageSnapshot,
}

pub(super) struct UsageRecords {
    historical_without_record: BTreeSet<(String, String)>,
    releases: stable_release::Cache,
    dir: PathBuf,
    rows: BTreeMap<(String, String), Record>,
}
fn record_name(tenant: &str, session: &str) -> String {
    use sha2::{Digest, Sha256};
    // Both validated identifiers can be 128 bytes. A combined literal name
    // would exceed a filesystem component's 255-byte limit.
    format!("{:x}.json", Sha256::digest(format!("{tenant}:{session}")))
}

/// UTF-8 byte cap. Never split a scalar or emit leading/trailing separators.
fn preview(input: &str, max: usize) -> Option<String> {
    use unicode_general_category::{GeneralCategory, get_general_category};
    let mut out = String::new();
    let mut separator = false;
    for c in input.chars() {
        if c.is_whitespace() || c.is_control() || get_general_category(c) == GeneralCategory::Format
        {
            separator = !out.is_empty();
            continue;
        }
        // Look past the cutoff so clipping never exposes the first few bytes
        // of a credential. Keep work bounded under the live metrics lock.
        if out.len() + usize::from(separator) + c.len_utf8() > max + 32 {
            break;
        }
        if separator {
            out.push(' ');
            separator = false;
        }
        out.push(c);
    }
    let mut out = jcode_provider_metadata::redact_key_tokens(&out).into_owned();
    out.truncate(out.floor_char_boundary(max));
    if out.ends_with(' ') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

impl UsageRecords {
    pub(super) fn load(root: &Path) -> Self {
        let dir = root.join("gateway-session-usage");
        let mut rows = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_file())
                    || entry.path().extension().is_none_or(|e| e != "json")
                {
                    continue;
                }
                let Some(mut record) = fs::File::open(entry.path())
                    .map_or_else(
                        |error| {
                            if error.kind() != std::io::ErrorKind::NotFound {
                                crate::gateway::oplog::log(format!(
                                    "Session usage read unavailable: {error}"
                                ));
                            }
                            None
                        },
                        Some,
                    )
                    .and_then(|f| {
                        serde_json::from_reader::<_, Record>(f).map_or_else(
                            |error| {
                                crate::gateway::oplog::log(format!(
                                    "Session usage record malformed: {error}"
                                ));
                                None
                            },
                            Some,
                        )
                    })
                else {
                    continue;
                };
                let row = &mut record.row;
                // Existing records bypass the normal write-side preview path.
                row.last_prompt = row.last_prompt.as_deref().and_then(|s| preview(s, 160));
                row.plan_title = row.plan_title.as_deref().and_then(|s| preview(s, 256));
                if let Some(error) = &mut row.last_error {
                    error.message =
                        jcode_provider_metadata::redact_key_tokens(&error.message).into_owned();
                }
                if valid_session_id(&row.tenant_id)
                    && valid_session_id(&row.session_id)
                    && entry.file_name().to_str()
                        == Some(&record_name(&row.tenant_id, &row.session_id))
                {
                    rows.insert((row.tenant_id.clone(), row.session_id.clone()), record);
                }
            }
        }
        Self {
            historical_without_record: BTreeSet::new(),
            dir,
            rows,
            releases: Default::default(),
        }
    }
    pub(super) fn start_release_refresh(&self) {
        self.releases.start();
    }
    pub(super) fn snapshot(&self, authenticated_admin: bool) -> Vec<SessionUsageSnapshot> {
        self.rows
            .values()
            .map(|r| {
                let mut row = r.row.clone();
                if !authenticated_admin {
                    row.last_error = None;
                    row.last_prompt = None;
                    row.prompt_count = None;
                    row.execution_env = None;
                    row.execution_env_local = None;
                    row.plan_title = None;
                }
                row
            })
            .collect()
    }
    pub(super) fn submitted(
        &mut self,
        tenant: &str,
        session: &str,
        prompt: &str,
        client_version: Option<&str>,
        client_os: Option<&str>,
        plan_title: Option<&str>,
    ) {
        let key = (tenant.to_owned(), session.to_owned());
        let mut record = self.rows.remove(&key).unwrap_or_else(|| Record {
            count: Some(0),
            row: SessionUsageSnapshot {
                tenant_id: tenant.into(),
                session_id: session.into(),
                prompt_count: (!self.historical_without_record.remove(&key)).then_some(0),
                last_prompt: None,
                last_error: None,
                execution_env: None,
                execution_env_local: None,
                runtime_version: None,
                stable_version_at_use: None,
                plan_title: None,
                client_version: None,
                client_os: None,
                provider: None,
                model: None,
                tokens: None,
                input_tokens: None,
                output_tokens: None,
                api_cost_usd: None,
            },
        });
        record.row.prompt_count = record.row.prompt_count.and_then(|n| n.checked_add(1));
        record.row.last_prompt = preview(prompt, 160);
        record.row.stable_version_at_use = self.releases.known(std::time::Instant::now());
        record.row.runtime_version = Some(jcode_build_meta::semver().to_owned());
        record.row.plan_title = plan_title.and_then(|s| preview(s, 256));
        record.row.client_os = client_os.map(str::to_owned);
        record.row.client_version = client_version.map(str::to_owned);
        self.store(key, record);
    }
    pub(super) fn served_error(&mut self, tenant: &str, session: &str, status: &str, detail: &str) {
        let key = (tenant.to_owned(), session.to_owned());
        // Rejected submissions must not allocate durable rows for arbitrary session IDs.
        let Some(mut record) = self.rows.remove(&key) else {
            return;
        };
        let code = status.split_whitespace().next().unwrap_or(status);
        record.row.last_error = Some(SessionErrorSnapshot {
            message: preview(&format!("{code}: {detail}"), 600).unwrap_or_else(|| status.into()),
            at_unix_s: super::now_unix_s(),
        });
        self.store(key, record);
    }
    pub(super) fn record(&mut self, turn: CompletedTurn) {
        if !valid_session_id(&turn.tenant) || !valid_session_id(&turn.session) {
            return;
        }
        let key = (turn.tenant.clone(), turn.session.clone());
        let previous = self.rows.get(&key);
        let (tokens, input, output, cost) = match previous {
            None if turn.count == 1 => (Some(0u64), Some(0u64), Some(0u64), Some(0.0)),
            Some(p) if p.count == Some(0) && turn.count == 1 => {
                (Some(0), Some(0), Some(0), Some(0.0))
            }
            Some(p) if p.count.and_then(|n| n.checked_add(1)) == Some(turn.count) => (
                p.row.tokens,
                p.row.input_tokens,
                p.row.output_tokens,
                p.row.api_cost_usd,
            ),
            _ => (None, None, None, None), // Legacy history or missing observations.
        };
        let usage = turn.usage.as_ref();
        let (execution_env, execution_env_local) = usage
            .and_then(|u| {
                let env = u.execution_env.clone();
                if env.is_none() && u.execution_env_local.is_none() {
                    return None;
                }
                // A turn submitted without a client identity cannot prove
                // locality; keep what earlier turns on the same env proved.
                let local = u.execution_env_local.or_else(|| {
                    let row = &previous?.row;
                    (env.is_some() && row.execution_env == env)
                        .then_some(row.execution_env_local)
                        .flatten()
                });
                Some((env, local))
            })
            .or_else(|| {
                let row = &previous?.row;
                Some((Some(row.execution_env.clone()?), row.execution_env_local))
            })
            .unwrap_or((None, None));
        let row = SessionUsageSnapshot {
            prompt_count: previous.and_then(|p| p.row.prompt_count),
            execution_env,
            execution_env_local,
            stable_version_at_use: previous.and_then(|p| p.row.stable_version_at_use.clone()),
            runtime_version: previous.and_then(|p| p.row.runtime_version.clone()),
            plan_title: previous.and_then(|p| p.row.plan_title.clone()),
            client_os: previous.and_then(|p| p.row.client_os.clone()),
            client_version: previous.and_then(|p| p.row.client_version.clone()),
            last_error: previous.and_then(|p| p.row.last_error.clone()),
            last_prompt: previous.and_then(|p| p.row.last_prompt.clone()),
            tenant_id: turn.tenant,
            session_id: turn.session,
            provider: Some(turn.provider).filter(|s| !s.is_empty()),
            model: usage.map(|u| u.model.clone()).filter(|s| !s.is_empty()),
            tokens: tokens
                .zip(usage.and_then(|u| u.tokens))
                .and_then(|(a, b)| a.checked_add(b)),
            input_tokens: input.and_then(|n| n.checked_add(usage?.input_tokens?)),
            output_tokens: output.and_then(|n| n.checked_add(usage?.output_tokens?)),
            api_cost_usd: cost
                .zip(usage.and_then(|u| u.api_cost_usd).filter(|n| *n >= 0.0))
                .map(|(a, b)| a + b)
                .filter(|n| n.is_finite()),
        };
        let record = Record {
            count: Some(turn.count),
            row,
        };
        self.store(key, record);
    }
    fn store(&mut self, key: (String, String), record: Record) {
        let persist = || -> anyhow::Result<()> {
            fs::create_dir_all(&self.dir)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
            serde_json::to_writer(&mut file, &record)?;
            file.as_file().sync_all()?;
            file.persist(self.dir.join(record_name(&key.0, &key.1)))?;
            Ok(())
        };
        if let Err(e) = persist() {
            crate::gateway::oplog::log(format!("gateway session usage write failed: {e:#}"));
        }
        self.rows.insert(key, record);
    }
}

#[cfg(test)]
mod tests;
