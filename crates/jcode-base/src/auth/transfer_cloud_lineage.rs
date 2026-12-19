// Purpose: Expose cloud credential metadata and relabel a validated receiver envelope for return.
// Invariants: Validate the destination label, update the envelope and nested credential together and enforce the transfer size limit.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// └── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
//! Relabel sanitized private cloud credential envelopes after receiver-side renames.
use super::*;

impl CloudCredentialTransfer {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn provider(&self) -> TransferProvider {
        self.provider
    }
    /// Relabel only a validated envelope when returning a renamed receiver record.
    pub fn with_label(self, label: &str) -> Result<Self, TransferError> {
        if !valid_cloud_label(label) {
            return Err(TransferError::LabelMismatch);
        }
        let mut envelope = parse_cloud(self.provider, &self.label, &self.bytes)?;
        envelope.label = label.to_owned();
        envelope.credential["label"] = label.into();
        let bytes = serde_json::to_vec(&envelope).map_err(|_| TransferError::InvalidPayload)?;
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(TransferError::TooLarge);
        }
        Ok(Self {
            bytes,
            label: label.to_owned(),
            provider: self.provider,
        })
    }
}
