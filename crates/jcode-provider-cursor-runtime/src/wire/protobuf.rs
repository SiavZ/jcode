// Purpose: Encode and scan wire fields and convert JSON values and MCP argument maps.
// Invariants: Enforce value limits and fall back to text decoding for noncanonical argument values.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/wire/protobuf.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/wire/protobuf.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire/inbound.rs
// └── crates/jcode-provider-cursor-runtime/src/wire/replies.rs
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};

/// Maximum recursion depth allowed during google.protobuf.Value encoding and decoding.
pub const MAX_VALUE_DEPTH: usize = 32;

/// Maximum payload size allowed for google.protobuf.Value bytes (10 MiB).
pub const MAX_VALUE_BYTES: usize = 10 * 1024 * 1024;

// --------------------------------------------------------------------------
// Protobuf Wire Primitives
// --------------------------------------------------------------------------

/// Encode an unsigned 64-bit integer into variable-length protobuf varint bytes.
pub fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Encode a length-delimited protobuf field (wire type 2).
pub fn field_ld(field: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    encode_varint((field << 3) | 2, &mut out);
    encode_varint(data.len() as u64, &mut out);
    out.extend_from_slice(data);
    out
}

/// Encode a varint protobuf field (wire type 0).
pub fn field_varint(field: u64, value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    encode_varint(field << 3, &mut out);
    encode_varint(value, &mut out);
    out
}

/// Encode a UTF-8 string field (wire type 2).
pub fn field_str(field: u64, s: &str) -> Vec<u8> {
    field_ld(field, s.as_bytes())
}

/// Encode a 64-bit fixed float/double field (wire type 1).
pub fn field_fixed64(field: u64, value: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    encode_varint((field << 3) | 1, &mut out);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

/// Encode a boolean field (wire type 0).
pub fn field_bool(field: u64, value: bool) -> Vec<u8> {
    field_varint(field, if value { 1 } else { 0 })
}

/// Read a varint from a byte slice.
pub fn read_varint(buf: &[u8]) -> Option<(u64, &[u8])> {
    let mut result = 0u64;
    let mut shift = 0u32;
    for (i, &byte) in buf.iter().enumerate() {
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some((result, &buf[i + 1..]));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// A parsed protobuf field header and data slice.
#[derive(Debug, Clone, Copy)]
pub struct PbWireField<'a> {
    pub field: u64,
    pub wire: u8,
    pub varint: u64,
    pub data: &'a [u8],
}

/// Iterate over top-level protobuf fields in a byte buffer.
pub fn iter_fields(mut buf: &[u8]) -> impl Iterator<Item = PbWireField<'_>> {
    std::iter::from_fn(move || {
        if buf.is_empty() {
            return None;
        }
        let (tag, rest) = read_varint(buf)?;
        let field = tag >> 3;
        let wire = (tag & 7) as u8;
        buf = rest;
        match wire {
            0 => {
                let (val, rest) = read_varint(buf)?;
                buf = rest;
                Some(PbWireField {
                    field,
                    wire,
                    varint: val,
                    data: &[],
                })
            }
            1 => {
                if buf.len() < 8 {
                    return None;
                }
                let data = &buf[..8];
                buf = &buf[8..];
                Some(PbWireField {
                    field,
                    wire,
                    varint: 0,
                    data,
                })
            }
            2 => {
                let (len, rest) = read_varint(buf)?;
                let len = len as usize;
                if rest.len() < len {
                    return None;
                }
                let data = &rest[..len];
                buf = &rest[len..];
                Some(PbWireField {
                    field,
                    wire,
                    varint: 0,
                    data,
                })
            }
            5 => {
                if buf.len() < 4 {
                    return None;
                }
                let data = &buf[..4];
                buf = &buf[4..];
                Some(PbWireField {
                    field,
                    wire,
                    varint: 0,
                    data,
                })
            }
            _ => None,
        }
    })
}

// --------------------------------------------------------------------------
// google.protobuf.Value Encoding & Decoding
// --------------------------------------------------------------------------

/// Encode a JSON value into `google.protobuf.Value` binary wire bytes with recursion depth check.
pub fn encode_google_protobuf_value(val: &Value, depth: usize) -> Result<Vec<u8>> {
    if depth > MAX_VALUE_DEPTH {
        bail!("google.protobuf.Value recursion depth limit ({MAX_VALUE_DEPTH}) exceeded");
    }

    match val {
        Value::Null => Ok(field_varint(1, 0)),
        Value::Number(num) => {
            let f = num.as_f64().unwrap_or(0.0);
            Ok(field_fixed64(2, f))
        }
        Value::String(s) => Ok(field_str(3, s)),
        Value::Bool(b) => Ok(field_bool(4, *b)),
        Value::Object(map) => {
            let mut struct_bytes = Vec::new();
            for (k, v) in map {
                let v_bytes = encode_google_protobuf_value(v, depth + 1)?;
                let mut entry = field_str(1, k);
                entry.extend(field_ld(2, &v_bytes));
                struct_bytes.extend(field_ld(1, &entry));
            }
            Ok(field_ld(5, &struct_bytes))
        }
        Value::Array(arr) => {
            let mut list_bytes = Vec::new();
            for item in arr {
                let item_bytes = encode_google_protobuf_value(item, depth + 1)?;
                list_bytes.extend(field_ld(1, &item_bytes));
            }
            Ok(field_ld(6, &list_bytes))
        }
    }
}

fn decode_map_key(bytes: &[u8]) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(key) => Some(key.to_owned()),
        Err(err) => {
            jcode_base::logging::debug(&format!("Skipping invalid Cursor map key: {err}"));
            None
        }
    }
}

/// Decode `google.protobuf.Value` binary wire bytes into a JSON value with depth and size bounds.
pub fn decode_google_protobuf_value(bytes: &[u8], depth: usize) -> Result<Value> {
    if depth > MAX_VALUE_DEPTH {
        bail!("google.protobuf.Value decoding depth limit ({MAX_VALUE_DEPTH}) exceeded");
    }
    if bytes.len() > MAX_VALUE_BYTES {
        bail!("google.protobuf.Value byte size limit ({MAX_VALUE_BYTES}) exceeded");
    }

    for f in iter_fields(bytes) {
        match f.field {
            1 => return Ok(Value::Null),
            2 => {
                if let Some(bytes) = f.data.first_chunk::<8>() {
                    let num_val = f64::from_le_bytes(*bytes);
                    if num_val.fract() == 0.0
                        && num_val >= (i64::MIN as f64)
                        && num_val <= (i64::MAX as f64)
                    {
                        return Ok(Value::Number(serde_json::Number::from(num_val as i64)));
                    }
                    if let Some(num) = serde_json::Number::from_f64(num_val) {
                        return Ok(Value::Number(num));
                    }
                    return Ok(Value::Number(serde_json::Number::from(0)));
                }
            }
            3 => {
                let s = std::str::from_utf8(f.data).context("Invalid UTF-8 in StringValue")?;
                return Ok(Value::String(s.to_string()));
            }
            4 => {
                return Ok(Value::Bool(f.varint != 0));
            }
            5 => {
                let mut map = Map::new();
                for entry_field in iter_fields(f.data) {
                    if entry_field.field == 1 && entry_field.wire == 2 {
                        let mut key = None;
                        let mut val = None;
                        for kv in iter_fields(entry_field.data) {
                            if kv.field == 1 && kv.wire == 2 {
                                key = decode_map_key(kv.data);
                            } else if kv.field == 2 && kv.wire == 2 {
                                val = match decode_google_protobuf_value(kv.data, depth + 1) {
                                    Ok(value) => Some(value),
                                    Err(err) => {
                                        jcode_base::logging::debug(&format!(
                                            "Skipping invalid Cursor map value: {err}"
                                        ));
                                        None
                                    }
                                };
                            }
                        }
                        if let (Some(k), Some(v)) = (key, val)
                            && k != "__proto__"
                            && k != "constructor"
                            && k != "prototype"
                        {
                            map.insert(k, v);
                        }
                    }
                }
                return Ok(Value::Object(map));
            }
            6 => {
                let mut arr = Vec::new();
                for item_field in iter_fields(f.data) {
                    if item_field.field == 1 && item_field.wire == 2 {
                        let item_val = decode_google_protobuf_value(item_field.data, depth + 1)?;
                        arr.push(item_val);
                    }
                }
                return Ok(Value::Array(arr));
            }
            _ => continue,
        }
    }

    bail!("Empty or unrecognized google.protobuf.Value payload");
}

// --------------------------------------------------------------------------
// McpArgs & Args Map Decoding
// --------------------------------------------------------------------------

/// Decode an inbound Cursor McpArgs `args` map (map<string, bytes>) into a JSON Object.
/// Falls back to UTF-8 JSON text decoding if canonical protobuf Value decoding fails.
pub fn decode_cursor_args_map(args_data: &[u8]) -> Result<Value> {
    let mut map = Map::new();

    for field in iter_fields(args_data) {
        if field.field == 2 && field.wire == 2 {
            // Entry in repeated map<string, bytes>
            let mut key = None;
            let mut val_bytes: Option<&[u8]> = None;
            for kv in iter_fields(field.data) {
                if kv.field == 1 && kv.wire == 2 {
                    key = decode_map_key(kv.data);
                } else if kv.field == 2 && kv.wire == 2 {
                    val_bytes = Some(kv.data);
                }
            }

            if let (Some(k), Some(bytes)) = (key, val_bytes) {
                if k == "__proto__" || k == "constructor" || k == "prototype" {
                    continue;
                }
                // Try canonical protobuf Value first
                let decoded = match decode_google_protobuf_value(bytes, 0) {
                    Ok(val) => val,
                    Err(_) => {
                        // Fallback: UTF-8 JSON text parse or string
                        match std::str::from_utf8(bytes) {
                            Ok(text) => match serde_json::from_str::<Value>(text) {
                                Ok(json_val) => json_val,
                                Err(_) => Value::String(text.to_string()),
                            },
                            Err(_) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
                        }
                    }
                };
                map.insert(k, decoded);
            }
        }
    }

    Ok(Value::Object(map))
}
