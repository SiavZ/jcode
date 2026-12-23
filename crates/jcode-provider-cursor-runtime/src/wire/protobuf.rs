// Purpose: Encode and scan wire fields and convert JSON values and MCP argument maps.
// Invariants: Reject incomplete executable fields and enforce value limits before falling back to compatible text arguments.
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
        if shift == 63 && byte > 1 {
            return None;
        }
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

fn read_field<'a>(buf: &mut &'a [u8]) -> Option<PbWireField<'a>> {
    let (tag, rest) = read_varint(buf)?;
    let field = tag >> 3;
    let wire = (tag & 7) as u8;
    if field == 0 || field >= 1 << 29 {
        return None;
    }
    let (varint, len, rest) = match wire {
        0 => {
            let (val, rest) = read_varint(rest)?;
            (val, 0, rest)
        }
        1 => (0, 8, rest),
        2 => {
            let (len, rest) = read_varint(rest)?;
            // Check the wire length before narrowing it on 32-bit hosts.
            if len > rest.len() as u64 {
                return None;
            }
            (0, len as usize, rest)
        }
        5 => (0, 4, rest),
        _ => return None,
    };
    let (data, rest) = rest.split_at_checked(len)?;
    *buf = rest;
    Some(PbWireField {
        field,
        wire,
        varint,
        data,
    })
}

/// Iterate over top-level protobuf fields in a byte buffer.
pub fn iter_fields(mut buf: &[u8]) -> impl Iterator<Item = PbWireField<'_>> {
    std::iter::from_fn(move || read_field(&mut buf))
}

/// Executable messages must not silently accept just a valid prefix.
pub fn checked_fields(mut buf: &[u8]) -> Result<Vec<PbWireField<'_>>> {
    let mut fields = Vec::new();
    while !buf.is_empty() {
        fields.push(read_field(&mut buf).context("Invalid or truncated Cursor protobuf field")?);
    }
    Ok(fields)
}

#[test]
fn oversized_field_length_cannot_wrap_to_a_short_payload() {
    let mut bytes = field_varint(1, 7);
    bytes.push(0x12);
    encode_varint(1 << 32, &mut bytes);
    assert!(checked_fields(&bytes).is_err());
    assert_eq!(iter_fields(&bytes).count(), 1);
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

/// Decode `google.protobuf.Value` binary wire bytes into a JSON value with depth and size bounds.
pub fn decode_google_protobuf_value(bytes: &[u8], depth: usize) -> Result<Value> {
    if depth > MAX_VALUE_DEPTH {
        bail!("google.protobuf.Value decoding depth limit ({MAX_VALUE_DEPTH}) exceeded");
    }
    if bytes.len() > MAX_VALUE_BYTES {
        bail!("google.protobuf.Value byte size limit ({MAX_VALUE_BYTES}) exceeded");
    }

    let mut rest = bytes;
    let f = read_field(&mut rest).context("Missing or truncated Cursor argument value")?;
    anyhow::ensure!(rest.is_empty(), "Ambiguous Cursor argument value");
    match (f.field, f.wire) {
        (1, 0) if f.varint == 0 => Ok(Value::Null),
        (2, 1) => {
            let number = f64::from_le_bytes(f.data.try_into()?);
            anyhow::ensure!(number.is_finite(), "Non-finite Cursor argument");
            if number.fract() == 0.0 && number >= i64::MIN as f64 && number < -(i64::MIN as f64) {
                return Ok(Value::from(number as i64));
            }
            Ok(Value::from(number))
        }
        (3, 2) => Ok(Value::String(std::str::from_utf8(f.data)?.into())),
        (4, 0) if f.varint <= 1 => Ok(Value::Bool(f.varint != 0)),
        (5, 2) => {
            let mut map = Map::new();
            for field in checked_fields(f.data)? {
                anyhow::ensure!(
                    (field.field, field.wire) == (1, 2),
                    "Invalid Cursor struct field"
                );
                let (key, value) = argument_entry(field.data)?;
                if !matches!(key, "__proto__" | "constructor" | "prototype") {
                    let value = decode_google_protobuf_value(value, depth + 1)?;
                    anyhow::ensure!(
                        map.insert(key.into(), value).is_none(),
                        "Duplicate Cursor struct key"
                    );
                }
            }
            Ok(Value::Object(map))
        }
        (6, 2) => {
            let mut items = Vec::new();
            for field in checked_fields(f.data)? {
                anyhow::ensure!(
                    (field.field, field.wire) == (1, 2),
                    "Invalid Cursor list field"
                );
                items.push(decode_google_protobuf_value(field.data, depth + 1)?);
            }
            Ok(Value::Array(items))
        }
        _ => bail!("Invalid Cursor argument value"),
    }
}

// --------------------------------------------------------------------------
// McpArgs & Args Map Decoding
// --------------------------------------------------------------------------

/// Both the top-level bytes map and nested Struct map require exactly one
/// key and value. Never silently drop a malformed option before execution.
fn argument_entry(entry: &[u8]) -> Result<(&str, &[u8])> {
    let mut key = None;
    let mut value = None;
    for field in checked_fields(entry)? {
        match (field.field, field.wire) {
            (1, 2) if key.is_none() => key = Some(std::str::from_utf8(field.data)?),
            (2, 2) if value.is_none() => value = Some(field.data),
            _ => bail!("Invalid or duplicate Cursor argument field"),
        }
    }
    Ok((
        key.context("Missing argument key")?,
        value.context("Missing argument value")?,
    ))
}

/// Older servers can send UTF-8 text instead of a protobuf Value. Do not
/// reinterpret broken binary frames or an oversized value as a string.
fn argument_value(bytes: &[u8]) -> Result<Value> {
    anyhow::ensure!(
        bytes.len() <= MAX_VALUE_BYTES,
        "Cursor argument exceeds byte limit"
    );
    match decode_google_protobuf_value(bytes, 0) {
        Ok(value) => Ok(value),
        Err(error) => {
            let text = std::str::from_utf8(bytes)?;
            if text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(error);
            }
            match serde_json::from_str(text) {
                Ok(value) => Ok(value),
                Err(_) => Ok(Value::String(text.into())),
            }
        }
    }
}

/// Decode an inbound Cursor McpArgs `args` map (map<string, bytes>).
pub fn decode_cursor_args_map(args_data: &[u8]) -> Result<Value> {
    let mut map = Map::new();
    for field in checked_fields(args_data)? {
        if field.field == 2 {
            anyhow::ensure!(field.wire == 2, "Invalid MCP argument field");
            let (key, bytes) = argument_entry(field.data)?;
            if !matches!(key, "__proto__" | "constructor" | "prototype") {
                let value = argument_value(bytes)?;
                anyhow::ensure!(
                    map.insert(key.into(), value).is_none(),
                    "Duplicate MCP argument"
                );
            }
        }
    }
    Ok(Value::Object(map))
}
