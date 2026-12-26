//! Purpose: Own scheduled delivery claims and fenced journal transitions.
//! Invariants: OS ownership excludes concurrent execution, conditional tokens fence receipts, uncertain effects never auto replay.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/delivery.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/delivery_tests.rs
//! ├── crates/jcode-app-core/src/ambient/delivery_types.rs
//! ├── crates/jcode-app-core/src/ambient/persistence.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: anyhow [runtime]
//! ├── external: chrono [runtime]
//! ├── external: rand [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/ambient/delivery.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! └── crates/jcode-app-core/src/ambient/delivery_tests.rs
use super::delivery_types::{DeliveryRecord, DeliveryState};
use super::persistence::ScheduledQueue;
use super::{ScheduleTarget, ScheduledItem};
use crate::storage;
use anyhow::Result;
use chrono::Utc;

#[cfg(test)]
use super::{AmbientManager, Priority, ScheduleRequest};

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;

/// Non-cloneable execution ownership. Dropping leaves the persisted claim for
/// recovery. A replacement owner writes a new token before attempting delivery.
pub struct DeliveryClaim {
    pub item: ScheduledItem,
    token: String,
    _owner: std::fs::File,
}

impl DeliveryRecord {
    pub(super) fn due_at(&self) -> Option<chrono::DateTime<Utc>> {
        match self.delivery {
            DeliveryState::Pending | DeliveryState::Claimed { .. } => Some(self.item.scheduled_for),
            DeliveryState::Retry { retry_at, .. } => Some(self.item.scheduled_for.max(retry_at)),
            _ => None,
        }
    }

    /// Its gated calls would be refused, because the app that approves the
    /// session's calls is away. The task stays queued until that is back or a
    /// person prompts.
    pub(super) fn held(&self) -> bool {
        match &self.item.target {
            ScheduleTarget::Ambient => false,
            ScheduleTarget::Session { session_id }
            | ScheduleTarget::Spawn {
                parent_session_id: session_id,
            } => crate::tool::client_approval::waits_for_host(session_id),
        }
    }
}

impl ScheduledQueue {
    pub fn remove_by_id(&mut self, id: &str) -> Result<Option<ScheduledItem>> {
        self.cancel_owned(id, None)
    }

    fn owner_lock(path: &std::path::Path, id: &str) -> Result<Option<std::fs::File>> {
        let directory = path.with_extension("claims");
        storage::ensure_dir(&directory)?;
        // Encode the complete ID, including legacy IDs, without path traversal.
        let name: String = id.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join(name))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Claim one due item in priority/time/insertion order. Keep the ownership
    /// lock through delivery and acknowledgement, including across await points.
    pub fn claim_direct(&mut self) -> Result<Option<DeliveryClaim>> {
        Ok(self.claim_due(true, Utc::now())?.pop())
    }

    pub(super) fn claim_ambient(
        &mut self,
        now: chrono::DateTime<Utc>,
    ) -> Result<Vec<DeliveryClaim>> {
        self.claim_due(false, now)
    }

    fn claim_due(
        &mut self,
        direct: bool,
        now: chrono::DateTime<Utc>,
    ) -> Result<Vec<DeliveryClaim>> {
        let path = self.path.clone();
        self.transact_records(|records| {
            for record in records.iter_mut() {
                if matches!(record.delivery, DeliveryState::Delivering { .. })
                    && Self::owner_lock(&path, &record.item.id)?.is_some()
                {
                    record.delivery = DeliveryState::Uncertain {
                        error: "Delivery owner exited after effect admission. Reconcile target before retry.".into(),
                    };
                }
            }
            let mut candidates: Vec<_> = records.iter_mut().filter(|r| {
                r.item.target.is_direct_delivery() == direct && r.due_at().is_some_and(|at| at <= now)
                    && !r.held()
            }).collect();
            candidates.sort_by(|a, b| b.item.priority.cmp(&a.item.priority)
                .then_with(|| a.item.scheduled_for.cmp(&b.item.scheduled_for)));
            let mut claims = Vec::new();
            for record in candidates {
                if let Some(owner) = Self::owner_lock(&path, &record.item.id)? {
                    let token = format!("{:032x}", rand::random::<u128>());
                    record.delivery = DeliveryState::Claimed { token: token.clone() };
                    claims.push(DeliveryClaim { item: record.item.clone(), token, _owner: owner });
                    if direct { break; }
                }
            }
            Ok(claims)
        })
    }

    /// False means cancellation or a newer claim fenced this delivery out.
    pub fn claim_current(&mut self, claim: &DeliveryClaim) -> Result<bool> {
        self.claims_current(std::slice::from_ref(claim))
    }

    pub(super) fn claims_current(&mut self, claims: &[DeliveryClaim]) -> Result<bool> {
        if claims.is_empty() {
            return Ok(true);
        }
        self.transact_records(|records| Ok(claims.iter().all(|claim| records.iter().any(|r| {
            r.item.id == claim.item.id
                && matches!(&r.delivery, DeliveryState::Claimed { token } | DeliveryState::Delivering { token } if token == &claim.token)
        }))))
    }

    pub fn begin_delivery(&mut self, claim: &DeliveryClaim) -> Result<bool> {
        self.begin_deliveries(std::slice::from_ref(claim), false)
    }

    /// The prompt is one effect. A fenced task invalidates the entire prepared prompt.
    pub(super) fn begin_deliveries(
        &mut self,
        claims: &[DeliveryClaim],
        visible: bool,
    ) -> Result<bool> {
        if claims.is_empty() {
            return Ok(true);
        }
        self.transact_records(|records| {
            let mut admitted = Vec::with_capacity(claims.len());
            for claim in claims {
                let Some(index) = records.iter().position(|record| {
                    record.item.id == claim.item.id
                        && matches!(&record.delivery, DeliveryState::Claimed { token } if token == &claim.token)
                }) else {
                    return Ok(false);
                };
                admitted.push((index, claim.token.clone()));
            }
            for (index, token) in admitted {
                records[index].delivery = DeliveryState::Delivering { token };
                records[index].visible_handoff = visible;
            }
            Ok(true)
        })
    }

    /// Only before any effect started. Leave cancelled or superseded claims untouched.
    pub(super) fn undo_unstarted_deliveries(&mut self, claims: &[DeliveryClaim]) -> Result<()> {
        if claims.is_empty() {
            return Ok(());
        }
        self.transact_records(|records| {
            for record in records {
                if let DeliveryState::Delivering { token } = &record.delivery
                    && claims
                        .iter()
                        .any(|claim| claim.item.id == record.item.id && claim.token == *token)
                {
                    record.visible_handoff = false;
                    record.delivery = DeliveryState::Claimed {
                        token: token.clone(),
                    };
                }
            }
            Ok(())
        })
    }

    pub fn finish_delivery(
        &mut self,
        claim: &DeliveryClaim,
        error: Option<String>,
    ) -> Result<bool> {
        self.transact_records(|records| {
            let Some(record) = records.iter_mut().find(|r| r.item.id == claim.item.id
                && matches!(&r.delivery, DeliveryState::Claimed { token } | DeliveryState::Delivering { token } if token == &claim.token)) else {
                return Ok(false);
            };
            record.delivery = match error {
                Some(error) if matches!(record.delivery, DeliveryState::Delivering { .. }) => DeliveryState::Uncertain { error },
                Some(error) => DeliveryState::Retry { error, retry_at: Utc::now() + chrono::Duration::seconds(30) },
                None => DeliveryState::Delivered { at: Utc::now() },
            };
            Ok(true)
        })
    }

    pub fn delivery_states(&mut self) -> Result<Vec<(ScheduledItem, DeliveryState)>> {
        self.transact_records(|records| {
            Ok(records
                .iter()
                .map(|r| (r.item.clone(), r.delivery.clone()))
                .collect())
        })
    }

    pub fn cancel_owned(&mut self, id: &str, owner: Option<&str>) -> Result<Option<ScheduledItem>> {
        self.transact_records(|records| {
            let Some(record) = records
                .iter_mut()
                .find(|r| r.item.id == id && r.delivery.active())
            else {
                return Ok(None);
            };
            if let Some(owner) = owner {
                anyhow::ensure!(
                    record.item.created_by_session == owner,
                    "Scheduled task belongs to another session"
                );
            }
            anyhow::ensure!(
                !record.visible_handoff || !matches!(record.delivery, DeliveryState::Delivering { .. }),
                "Cannot cancel a scheduled task already handed to a visible cycle. Stop it in its terminal."
            );
            record.delivery = DeliveryState::Cancelled { at: Utc::now() };
            Ok(Some(record.item.clone()))
        })
    }
}
