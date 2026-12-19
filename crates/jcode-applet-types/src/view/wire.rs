// Purpose: Serialize node identity and fallback alongside the component tag and decode future components losslessly.
// Invariants: Reject malformed known variants and non-string metadata while preserving unknown component fields.
// Outbound module/file tree:
// crates/jcode-applet-types/src/view/wire.rs
// ├── crates/jcode-applet-types/src/view.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-applet-types/src/view/wire.rs
// └── crates/jcode-applet-types/src/view.rs
use super::{KNOWN_TYPES, Node, NodeKind};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut value = match &self.kind {
            NodeKind::Unknown { type_name, raw } => {
                let mut map = raw.clone();
                map.insert("type".into(), Value::String(type_name.clone()));
                Value::Object(map)
            }
            kind => serde_json::to_value(kind).map_err(serde::ser::Error::custom)?,
        };
        if let Value::Object(map) = &mut value {
            if let Some(key) = &self.key {
                map.insert("key".into(), Value::String(key.clone()));
            }
            if let Some(fallback) = &self.fallback {
                map.insert("fallback".into(), Value::String(fallback.clone()));
            }
        }
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut value = Value::deserialize(deserializer)?;
        let map = value
            .as_object_mut()
            .ok_or_else(|| D::Error::custom("applet node must be an object"))?;
        let key = take_string(map, "key").map_err(D::Error::custom)?;
        let fallback = take_string(map, "fallback").map_err(D::Error::custom)?;
        let type_name = map
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("applet node is missing a string `type`"))?
            .to_owned();
        let kind = if KNOWN_TYPES.contains(&type_name.as_str()) {
            // Known types are strict: a malformed known node is an error, not
            // silently unknown.
            serde_json::from_value(value)
                .map_err(|error| D::Error::custom(format!("invalid `{type_name}` node: {error}")))?
        } else {
            let mut raw = std::mem::take(map);
            raw.remove("type");
            NodeKind::Unknown { type_name, raw }
        };
        Ok(Node {
            key,
            fallback,
            kind,
        })
    }
}

fn take_string(map: &mut Map<String, Value>, field: &str) -> Result<Option<String>, String> {
    match map.remove(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("applet node `{field}` must be a string")),
    }
}
