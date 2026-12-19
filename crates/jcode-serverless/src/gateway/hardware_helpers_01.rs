// Purpose: Sum logical session bytes per tenant and per JSON file with a bounded traversal.
// Invariants: Check directory and file metadata without following symlinks and validate tenant directory names.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/hardware_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/hardware_helpers_01.rs
// └── crates/jcode-serverless/src/gateway/hardware.rs
fn real_dir(path: &Path) -> Option<fs::ReadDir> {
    fs::symlink_metadata(path)
        .map_or_else(
            |error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    crate::gateway::oplog::log(format!("Hardware sample unavailable: {error}"));
                }
                None
            },
            Some,
        )?
        .is_dir()
        .then(|| {
            fs::read_dir(path).map_or_else(
                |error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        crate::gateway::oplog::log(format!("Hardware sample unavailable: {error}"));
                    }
                    None
                },
                Some,
            )
        })
        .flatten()
}

fn session_bytes(root: &Path) -> DiskSample {
    let mut out = BTreeMap::new();
    let mut budget = 32768usize;
    let Some(entries) = real_dir(&root.join("tenants")) else {
        return out;
    };
    for entry in entries.take(MAX_TENANTS).flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !super::valid_session_id(&name) {
            continue;
        }
        let Some(mut files) = real_dir(&entry.path().join("sessions")) else {
            continue;
        };
        let mut per_session = BTreeMap::new();
        let size = files.try_fold(0u64, |sum, file| {
            budget = budget.checked_sub(1)?;
            let path = file
                .map_or_else(
                    |error| {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            crate::gateway::oplog::log(format!(
                                "Hardware sample unavailable: {error}"
                            ));
                        }
                        None
                    },
                    Some,
                )?
                .path();
            let meta = fs::symlink_metadata(&path).map_or_else(
                |error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        crate::gateway::oplog::log(format!("Hardware sample unavailable: {error}"));
                    }
                    None
                },
                Some,
            )?;
            let len = if meta.is_file() { meta.len() } else { 0 };
            if meta.is_file()
                && let Some(id) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".json"))
            {
                per_session.insert(id.to_owned(), len);
            }
            sum.checked_add(len)
        });
        if let Some(n) = size {
            out.insert(name, (n, per_session));
        }
        if budget == 0 {
            break;
        }
    }
    out
}
