// Purpose: Coordinate cross-generation ownership and one-use continuation receipts for draining turns.
// Invariants: Bind server-stored state to the original request and expire receipts before admitting a resume.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway/turn_types.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/request.rs
// ├── crates/jcode-serverless/src/gateway/sessions.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// └── crates/jcode-serverless/src/gateway/turns_tests.rs
//! Purpose: Cooperative rolling upgrade. Never accept a continuation supplied by a client.
//! The client only carries a one-use receipt for state stored by the old executor.
use super::*;
use anyhow::{Context, ensure};
use serde_json::Value;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Headers {
    pub enabled: bool,
    pub resume: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Pending {
    tenant: String,
    session: String,
    turn: String,
    token: String,
    expires: u64,
    request: TurnRequest,
    state: Value,
    usage: Option<TurnUsage>,
}

/// Held until the agent, its registry and its room lease have been dropped.
/// Different generations share the tenant volume but not their cancellation maps.
pub(super) struct Lease {
    _lock: std::fs::File,
    path: PathBuf,
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Close alone waits for inherited duplicates; this private owner never delegates.
        if let Err(error) = self._lock.unlock() {
            super::oplog::log(format!("Turn lease release failed: {error}"));
        }
    }
}

#[cfg(test)]
mod lease_tests {
    use super::*;

    #[test]
    fn lease_owner_releases_inherited_description_without_releasing_next_owner() {
        let root = tempfile::tempdir().unwrap();
        let ctx = TenantContext::remote(
            TenantId::remote("lease-owner-test").unwrap(),
            root.path(),
            "http://127.0.0.1:1",
            SecretString::new("test-grant"),
        )
        .unwrap();
        let owner = Lease::acquire(&ctx, "session").unwrap().unwrap();
        let inherited = owner._lock.try_clone().unwrap();
        assert!(Lease::acquire(&ctx, "session").unwrap().is_none());
        drop(owner);
        let next = Lease::acquire(&ctx, "session")
            .unwrap()
            .expect("owner release must not depend on inherited descriptor lifetime");
        drop(inherited);
        assert!(Lease::acquire(&ctx, "session").unwrap().is_none());
        drop(next);
        assert!(Lease::acquire(&ctx, "session").unwrap().is_some());
    }
}
impl Lease {
    /// None means a live owner. Never conflate a storage failure with contention.
    pub fn acquire(ctx: &TenantContext, session: &str) -> Result<Option<Self>> {
        ensure!(
            ctx.store.tenant_id() == &ctx.tenant_id && valid_session_id(session),
            "invalid turn scope"
        );
        let dir = ctx.store.resolve("handoffs")?;
        std::fs::create_dir_all(&dir)?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(format!("{session}.lock")))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
        Ok(Some(Self {
            _lock: lock,
            path: dir.join(format!("{session}.json")),
        }))
    }
    pub fn admit(
        &self,
        ctx: &TenantContext,
        session: &str,
        turn: &str,
        request: &TurnRequest,
        token: Option<&str>,
    ) -> Result<Option<(Value, Option<TurnUsage>)>> {
        let raw = match std::fs::read(&self.path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ensure!(token.is_none(), "no pending handoff");
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let pending: Pending = serde_json::from_slice(&raw)?;
        if pending.expires < now_unix_s() {
            ensure!(token.is_none() && pending.turn != turn, "expired handoff");
            std::fs::remove_file(&self.path)?;
            return Ok(None);
        }
        let token = token.context("session waiting for handoff")?;
        ensure!(
            pending.tenant == ctx.tenant_id.as_key()
                && pending.session == session
                && pending.turn == turn
                && ct_eq(pending.token.as_bytes(), token.as_bytes())
                && pending.request.provider == request.provider
                && pending.request.prompt == request.prompt
                && serde_json::to_value(&pending.request.context)?
                    == serde_json::to_value(&request.context)?,
            "handoff mismatch"
        );
        // Consume under the exclusive lease before admitting any new side effects.
        std::fs::remove_file(&self.path)?;
        Ok(Some((pending.state, pending.usage)))
    }
    pub fn publish(
        &self,
        ctx: &TenantContext,
        session: &str,
        turn: &str,
        request: &TurnRequest,
        state: Value,
        usage: Option<TurnUsage>,
    ) -> Result<String> {
        let token = uuid::Uuid::new_v4().to_string();
        let pending = Pending {
            tenant: ctx.tenant_id.as_key().into(),
            session: session.into(),
            turn: turn.into(),
            token: token.clone(),
            expires: now_unix_s() + 120,
            request: request.clone(),
            state,
            usage,
        };
        let mut tmp = tempfile::NamedTempFile::new_in(
            self.path.parent().context("handoff path has no parent")?,
        )?;
        serde_json::to_writer(&mut tmp, &pending)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(token)
    }
}

tokio::task_local! {static CURRENT: Boundary;}
pub(super) struct Boundary {
    pub drain: Arc<AtomicBool>,
    pub enabled: bool,
    pub resumed: std::cell::RefCell<Option<Value>>,
    pub outgoing: Arc<StdMutex<Option<Value>>>,
}
impl Boundary {
    pub async fn run<T>(self, task: impl Future<Output = T>) -> T {
        CURRENT.scope(self, task).await
    }
}
/// Local agents and old clients never yield execution.
pub fn requested() -> bool {
    CURRENT
        .try_with(|b| b.enabled && b.drain.load(Ordering::Acquire))
        .unwrap_or(false)
}
pub fn take_resume() -> Option<Value> {
    // Ordinary turns run without a handoff task-local scope.
    CURRENT.try_with(|b| b.resumed.take()).unwrap_or(None)
}
pub fn yield_state(state: Value) -> bool {
    CURRENT
        .try_with(|b| {
            if !b.enabled || !b.drain.load(Ordering::Acquire) {
                return false;
            }
            *b.outgoing.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
            true
        })
        .unwrap_or(false)
}

/// Count provider work across all legs, preserving unknown measurements.
pub(super) fn merge_usage(previous: Option<TurnUsage>, result: &mut TurnResult) {
    if let (Some(a), Some(b)) = (previous, result.usage.as_mut()) {
        let sum = |x: Option<u64>, y: Option<u64>| x.zip(y).and_then(|(x, y)| x.checked_add(y));
        b.tokens = sum(a.tokens, b.tokens);
        b.input_tokens = sum(a.input_tokens, b.input_tokens);
        b.output_tokens = sum(a.output_tokens, b.output_tokens);
        b.api_cost_usd = a.api_cost_usd.zip(b.api_cost_usd).map(|(x, y)| x + y);
    }
}
