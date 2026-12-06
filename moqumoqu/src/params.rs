//! Control message parameters and track/object properties.
//!
//! Both are lists of key-value pairs whose types are delta-encoded: each entry
//! stores the difference from the previous entry's type.

use crate::{DecodeError, DecodeResult, NeedMore, varint};

const LARGEST_OBJECT: u64 = 0x09;
const FORWARD: u64 = 0x10;
const SUBSCRIBER_PRIORITY: u64 = 0x20;
const LOCATION_FILTER: u64 = 0x21;
const GROUP_ORDER: u64 = 0x22;
const SWITCH_FROM: u64 = 0x24;
const SUBGROUP_FILTER: u64 = 0x25;
const OBJECT_ID_FILTER: u64 = 0x26;
const PRIORITY_FILTER: u64 = 0x27;
const OBJECT_PROPERTY_FILTER: u64 = 0x28;
const TRACK_PROPERTY_FILTER: u64 = 0x29;
const TRACK_NAMESPACE_PREFIX: u64 = 0x34;
const INCLUDE_PROPERTIES: u64 = 0x35;

/// The decoded wire value of a parameter or property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    VarInt(u64),
    Uint8(u8),
    Bytes(Vec<u8>),
    Location { group: u64, object: u64 },
    Filter(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: u64,
    pub value: Value,
}

enum Shape {
    Uint8,
    VarInt,
    Bytes,
    Location,
    Filter,
    Namespace,
}

fn shape(kind: u64) -> Shape {
    match kind {
        FORWARD | SUBSCRIBER_PRIORITY | GROUP_ORDER | INCLUDE_PROPERTIES => Shape::Uint8,
        LARGEST_OBJECT => Shape::Location,
        LOCATION_FILTER => Shape::Filter,
        TRACK_NAMESPACE_PREFIX => Shape::Namespace,
        SWITCH_FROM
        | SUBGROUP_FILTER
        | OBJECT_ID_FILTER
        | PRIORITY_FILTER
        | OBJECT_PROPERTY_FILTER
        | TRACK_PROPERTY_FILTER => Shape::Bytes,
        _ if kind % 2 == 0 => Shape::VarInt,
        _ => Shape::Bytes,
    }
}

/// Reads one parameter value for `kind`, returning it and the bytes consumed.
fn parse_value(input: &[u8], kind: u64) -> DecodeResult<(Value, usize)> {
    match shape(kind) {
        Shape::Uint8 => {
            let byte = *input.first().ok_or(NeedMore)?;
            Ok((Value::Uint8(byte), 1))
        }
        Shape::VarInt => {
            let (value, len) = varint::get(input)?;
            Ok((Value::VarInt(value), len))
        }
        Shape::Bytes => {
            let (len, a) = varint::get(input)?;
            let len = len as usize;
            if len > u16::MAX as usize {
                return Err(DecodeError::Invalid);
            }
            if input.len() < a + len {
                return Err(DecodeError::NeedMore);
            }
            Ok((Value::Bytes(input[a..a + len].to_vec()), a + len))
        }
        Shape::Location => {
            let (group, a) = varint::get(input)?;
            let (object, b) = varint::get(&input[a..])?;
            Ok((Value::Location { group, object }, a + b))
        }
        Shape::Filter => {
            let (filter, a) = varint::get(input)?;
            let fields = match filter {
                0 | 5 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                _ => return Err(DecodeError::Invalid),
            };
            let mut consumed = a;
            for _ in 0..fields {
                let (_, len) = varint::get(&input[consumed..])?;
                consumed += len;
            }
            Ok((Value::Filter(filter), consumed))
        }
        Shape::Namespace => {
            let (count, a) = varint::get(input)?;
            let mut consumed = a;
            for _ in 0..count {
                let (len, b) = varint::get(&input[consumed..])?;
                consumed += b + len as usize;
                if input.len() < consumed {
                    return Err(DecodeError::NeedMore);
                }
            }
            Ok((Value::Bytes(input[a..consumed].to_vec()), consumed))
        }
    }
}

/// Parses `count` parameters from a control message payload.
pub fn parse_parameters(input: &[u8], count: u64) -> DecodeResult<(Vec<Entry>, usize)> {
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut previous_type = 0u64;
    for _ in 0..count {
        let (delta, a) = varint::get(&input[offset..])?;
        let kind = previous_type.checked_add(delta).ok_or(NeedMore)?;
        let (value, b) = parse_value(&input[offset + a..], kind)?;
        offset += a + b;
        previous_type = kind;
        entries.push(Entry { kind, value });
    }
    Ok((entries, offset))
}

/// Parses a property value. Unlike message parameters, track and object
/// properties use parity alone: even types carry a varint, odd types carry
/// length-prefixed bytes. LOC Timestamp (0x10) is a varint here, not the
/// message parameter FORWARD byte.
fn parse_property_value(input: &[u8], kind: u64) -> DecodeResult<(Value, usize)> {
    if kind % 2 == 0 {
        let (value, len) = varint::get(input)?;
        Ok((Value::VarInt(value), len))
    } else {
        let (len, a) = varint::get(input)?;
        let len = len as usize;
        if len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        if input.len() < a + len {
            return Err(DecodeError::NeedMore);
        }
        Ok((Value::Bytes(input[a..a + len].to_vec()), a + len))
    }
}

/// Parses a track or object property list, which runs to the end of the payload.
pub fn parse_properties(input: &[u8]) -> DecodeResult<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut previous_type = 0u64;
    while offset < input.len() {
        let (delta, a) = varint::get(&input[offset..])?;
        let kind = previous_type.checked_add(delta).ok_or(NeedMore)?;
        let (value, b) = parse_property_value(&input[offset + a..], kind)?;
        offset += a + b;
        previous_type = kind;
        entries.push(Entry { kind, value });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_with_mixed_shapes() {
        let mut bytes = Vec::new();
        // LARGEST_OBJECT (0x09) as a bare location.
        varint::put(&mut bytes, LARGEST_OBJECT);
        varint::put(&mut bytes, 10);
        varint::put(&mut bytes, 2);
        // FORWARD (0x10) as a byte; delta from 0x09 is 0x07.
        varint::put(&mut bytes, FORWARD - LARGEST_OBJECT);
        bytes.push(1);
        // LOCATION_FILTER (0x21) with filter type NextObject (5); delta 0x11.
        varint::put(&mut bytes, LOCATION_FILTER - FORWARD);
        varint::put(&mut bytes, 5);

        let (entries, consumed) = parse_parameters(&bytes, 3).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(
            entries[0],
            Entry {
                kind: LARGEST_OBJECT,
                value: Value::Location { group: 10, object: 2 }
            }
        );
        assert_eq!(entries[1].kind, FORWARD);
        assert_eq!(entries[1].value, Value::Uint8(1));
        assert_eq!(entries[2].kind, LOCATION_FILTER);
        assert_eq!(entries[2].value, Value::Filter(5));
    }

    #[test]
    fn properties_use_parity_for_the_value_shape() {
        let mut bytes = Vec::new();
        // Even type (0x02): varint value.
        varint::put(&mut bytes, 0x02);
        varint::put(&mut bytes, 7);
        // Odd type (0x03): length-prefixed bytes; delta 1.
        varint::put(&mut bytes, 0x01);
        varint::put(&mut bytes, 2);
        bytes.extend_from_slice(b"ab");

        let entries = parse_properties(&bytes).unwrap();
        assert_eq!(entries[0].value, Value::VarInt(7));
        assert_eq!(entries[1].value, Value::Bytes(b"ab".to_vec()));
    }

    #[test]
    fn truncated_parameter_needs_more() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, LARGEST_OBJECT);
        varint::put(&mut bytes, 10);
        assert_eq!(parse_parameters(&bytes, 1), Err(DecodeError::NeedMore));
    }
}
