// Purpose: Prepare synthetic credentials and multi-account source stores for Unix transfer tests.
// Invariants: Use canonical temporary directories and separate selected from unrelated fixture data.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
// ├── crates/jcode-base/src/auth/transfer/tests/local.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
// └── crates/jcode-base/src/auth/transfer/tests/local.rs
use super::cloud::cloud_keys;
use super::*;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::{Arc, Barrier};

const FUTURE: i64 = 4_102_444_800_000;

// secure_publish refuses symlinked ancestors by design, and macOS keeps the
// temp dir under the /var -> /private/var symlink, so start from its real path.
fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

fn cloud_fixture(provider: TransferProvider, label: &str) -> Vec<u8> {
    let credential = match provider {
        TransferProvider::OpenAi => {
            json!({"label": label, "access_token": "synthetic-access", "refresh_token": "synthetic-refresh", "account_id": "synthetic-id", "expires_at": 1})
        }
        TransferProvider::Claude => {
            json!({"label": label, "access": "synthetic-access", "refresh": "synthetic-refresh", "email": "synthetic@example.invalid", "expires": 1})
        }
    };
    serde_json::to_vec(
        &json!({"version": 2, "provider": provider, "label": label, "credential": credential}),
    )
    .unwrap()
}

fn revised(bytes: &[u8], key: &str, value: Value) -> Vec<u8> {
    let mut envelope: Value = serde_json::from_slice(bytes).unwrap();
    envelope["credential"][key] = value;
    serde_json::to_vec(&envelope).unwrap()
}

fn fixture(provider: TransferProvider, token: &str) -> Vec<u8> {
    let credential = match provider {
        TransferProvider::OpenAi => json!({
            "access_token": token, "refresh_token": "synthetic-refresh",
            "expires_at": FUTURE, "account_id": "synthetic-account"
        }),
        TransferProvider::Claude => json!({
            "access": token, "refresh": "synthetic-refresh", "expires": FUTURE,
            "scopes": ["user:inference"], "subscription_type": "max"
        }),
    };
    serde_json::to_vec(&json!({"version": 1, "provider": provider, "credential": credential}))
        .unwrap()
}

fn source(home: &Path, provider: TransferProvider) -> Vec<u8> {
    let accounts = match provider {
        TransferProvider::OpenAi => json!({
            "openai_accounts": [
                {"label": "first", "access_token": "not-selected", "refresh_token": "not-selected-refresh", "expires_at": FUTURE},
                {"label": "second", "access_token": "selected", "refresh_token": "selected-refresh", "expires_at": FUTURE, "email": "not-copied@example.invalid"}
            ], "active_openai_account": "second", "unrelated": "do-not-copy"
        }),
        TransferProvider::Claude => json!({
            "anthropic_accounts": [
                {"label": "first", "access": "not-selected", "refresh": "not-selected-refresh", "expires": FUTURE},
                {"label": "second", "access": "selected", "refresh": "selected-refresh", "expires": FUTURE, "email": "not-copied@example.invalid"}
            ], "active_anthropic_account": "second", "unrelated": "do-not-copy"
        }),
    };
    let bytes = serde_json::to_vec(&accounts).unwrap();
    fs::write(home.join(provider.store_name()), &bytes).unwrap();
    bytes
}

mod cloud_handoff;
mod cloud_merge;
mod local;
