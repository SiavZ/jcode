// Purpose: Store per-turn opaque blobs and answer AgentService reads and writes.
// Invariants: Echo the request number, acknowledge writes and return empty data for a missing key.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/blobs.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/blobs.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// └── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
use anyhow::Result;
use std::collections::HashMap;

pub(super) fn handle_blob(
    data: &[u8],
    blob_store: &mut HashMap<Vec<u8>, Vec<u8>>,
    send: impl FnOnce(Vec<u8>) -> Result<()>,
) -> Result<()> {
    let mut kv_id = 0u32;
    let mut get_blob_id: Option<Vec<u8>> = None;
    let mut set_blob: Option<(Vec<u8>, Vec<u8>)> = None;
    for field in crate::wire::iter_fields(data) {
        match field.field {
            1 if field.wire == 0 => kv_id = field.varint as u32,
            2 if field.wire == 2 => {
                let id = crate::wire::iter_fields(field.data)
                    .find(|f| f.field == 1 && f.wire == 2)
                    .map(|f| f.data.to_vec());
                get_blob_id = id;
            }
            3 if field.wire == 2 => {
                let mut id = None;
                let mut blob = None;
                for f in crate::wire::iter_fields(field.data) {
                    if f.field == 1 && f.wire == 2 {
                        id = Some(f.data.to_vec());
                    } else if f.field == 2 && f.wire == 2 {
                        blob = Some(f.data.to_vec());
                    }
                }
                if let (Some(id), Some(blob)) = (id, blob) {
                    set_blob = Some((id, blob));
                }
            }
            _ => {}
        }
    }
    let reply = if let Some((id, blob)) = set_blob {
        blob_store.insert(id, blob);
        crate::wire::encode_kv_set_blob_ack(kv_id)
    } else if let Some(id) = get_blob_id {
        let blob = blob_store.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        crate::wire::encode_kv_get_blob_result(kv_id, blob)
    } else {
        anyhow::bail!("Invalid Cursor agent KV request");
    };
    send(crate::wire::connect_frame(&reply))
}
