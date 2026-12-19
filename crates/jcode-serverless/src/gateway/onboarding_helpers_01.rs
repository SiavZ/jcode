// Purpose: Sample onboarding rows on a background thread for authenticated status requests.
// Invariants: Skip non-directories and invalid tenants and return cached rows while another sample is pending.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/onboarding_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/onboarding_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// └── crates/jcode-serverless/src/gateway/onboarding.rs
use super::*;

fn sample(root: &Path) -> Vec<TenantOnboardingSnapshot> {
    let Ok(dir) = std::fs::read_dir(root.join("tenants")) else {
        return Vec::new();
    };
    let mut out: Vec<_> = dir
        .take(1024)
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.to_owned();
            TenantId::remote(&id).map_or_else(
                |error| {
                    crate::gateway::oplog::log(format!(
                        "Invalid onboarding tenant directory: {error}"
                    ));
                    None
                },
                Some,
            )?;
            entry
                .file_type()
                .map_or_else(
                    |error| {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            crate::gateway::oplog::log(format!(
                                "Onboarding metadata unavailable: {error}"
                            ));
                        }
                        None
                    },
                    Some,
                )?
                .is_dir()
                .then(|| snapshot_tenant(&id, &entry.path()))
        })
        .collect();
    out.sort_unstable_by(|a, b| a.tenant_id.cmp(&b.tenant_id));
    out
}
impl OnboardingCache {
    pub(in crate::gateway) fn get(
        &mut self,
        admin: bool,
        root: &Path,
    ) -> Vec<TenantOnboardingSnapshot> {
        if !admin {
            return Vec::new();
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(rows) => self.rows = rows,
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.rows.clone(),
                Err(_) => {}
            }
            self.pending = None;
        }
        if self
            .attempted
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.attempted = Some(Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            let root = root.to_owned();
            if std::thread::Builder::new()
                .name("tenant-onboarding".into())
                .spawn(move || {
                    if tx.send(sample(&root)).is_err() {
                        crate::gateway::oplog::log("Onboarding sampler receiver closed; retaining the last published sample");
                    }
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
        self.rows.clone()
    }
}
