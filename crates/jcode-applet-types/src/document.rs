// Purpose: Collect a view, title, local state and asset declarations into the unit patched by the host.
// Invariants: Require a revision and view. Missing state becomes an empty object and absent assets become an empty list.
// Outbound module/file tree:
// crates/jcode-applet-types/src/document.rs
// ├── crates/jcode-applet-types/src/asset.rs
// ├── crates/jcode-applet-types/src/view.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-applet-types/src/document.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-applet-types/src/message.rs
// ├── crates/jcode-applet-types/src/patch.rs
// ├── crates/jcode-applet-types/src/validate.rs
// └── crates/jcode-applet-types/tests/applet_types.rs
use crate::asset::AssetDecl;
use crate::view::View;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Everything needed to render an instance: the complete, validated unit the
/// host stores, persists and restores.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Monotonic. Patches carry the revision they apply to.
    pub revision: u64,
    pub title: String,
    pub view: View,
    /// Values bound by inputs, toggles, selects and tabs, keyed by `bind`.
    #[serde(default = "empty_object")]
    pub state: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<AssetDecl>,
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}
