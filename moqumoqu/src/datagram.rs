//! Object datagrams (draft-22).
//!
//! A datagram carries one object outside the stream flow-control machinery.
//! The type bits follow `0b00X0XXXX`:
//!
//! - `0x01` properties present
//! - `0x02` end of group
//! - `0x04` object ID omitted (assumed 0)
//! - `0x08` publisher priority omitted
//! - `0x20` status replaces the payload

use crate::{DecodeError, DecodeResult, NeedMore, params, varint};

const PROPERTIES: u8 = 0x01;
const END_OF_GROUP: u8 = 0x02;
const ZERO_OBJECT_ID: u8 = 0x04;
const DEFAULT_PRIORITY: u8 = 0x08;
const STATUS: u8 = 0x20;
const INVALID_BITS: u8 = 0xD0;

/// One decoded object datagram. `payload` is `None` for a status-only object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDatagram<'a> {
    pub track_alias: u64,
    pub group_id: u64,
    pub object_id: u64,
    pub publisher_priority: Option<u8>,
    pub properties: Vec<params::Entry>,
    pub payload: Option<&'a [u8]>,
    pub status: Option<u64>,
    pub end_of_group: bool,
}

/// Encodes a payload datagram without properties.
pub fn encode_datagram(
    track_alias: u64,
    group_id: u64,
    object_id: u64,
    publisher_priority: Option<u8>,
    end_of_group: bool,
    payload: &[u8],
) -> Vec<u8> {
    encode_datagram_with_properties(
        track_alias,
        group_id,
        object_id,
        publisher_priority,
        end_of_group,
        &[],
        payload,
    )
}

/// Encodes a payload datagram with a property block.
pub fn encode_datagram_with_properties(
    track_alias: u64,
    group_id: u64,
    object_id: u64,
    publisher_priority: Option<u8>,
    end_of_group: bool,
    properties: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let mut kind = 0u8;
    if !properties.is_empty() {
        kind |= PROPERTIES;
    }
    if object_id == 0 {
        kind |= ZERO_OBJECT_ID;
    }
    if publisher_priority.is_none() {
        kind |= DEFAULT_PRIORITY;
    }
    if end_of_group {
        kind |= END_OF_GROUP;
    }

    let mut out = Vec::new();
    varint::put(&mut out, u64::from(kind));
    varint::put(&mut out, track_alias);
    varint::put(&mut out, group_id);
    if object_id != 0 {
        varint::put(&mut out, object_id);
    }
    if let Some(priority) = publisher_priority {
        out.push(priority);
    }
    if !properties.is_empty() {
        varint::put(&mut out, properties.len() as u64);
        out.extend_from_slice(properties);
    }
    out.extend_from_slice(payload);
    out
}

/// Decodes one datagram from the start of `input`.
///
/// Returns the datagram and the number of bytes consumed. For a payload
/// datagram the rest of `input` is the payload, so the consumed length is
/// `input.len()`.
pub fn parse_datagram(input: &[u8]) -> DecodeResult<(ObjectDatagram<'_>, usize)> {
    let (kind, a) = varint::get(input)?;
    if kind > u64::from(u8::MAX) {
        return Err(DecodeError::Invalid);
    }
    let kind = kind as u8;
    if kind & INVALID_BITS != 0 || (kind & STATUS != 0 && kind & END_OF_GROUP != 0) {
        return Err(DecodeError::Invalid);
    }

    let (track_alias, b) = varint::get(&input[a..])?;
    let (group_id, c) = varint::get(&input[a + b..])?;
    let mut offset = a + b + c;

    let object_id = if kind & ZERO_OBJECT_ID != 0 {
        0
    } else {
        let (id, n) = varint::get(&input[offset..])?;
        offset += n;
        id
    };

    let publisher_priority = if kind & DEFAULT_PRIORITY != 0 {
        None
    } else {
        let priority = *input.get(offset).ok_or(NeedMore)?;
        offset += 1;
        Some(priority)
    };

    let properties = if kind & PROPERTIES != 0 {
        let (len, n) = varint::get(&input[offset..])?;
        let len = len as usize;
        if len == 0 || len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        let start = offset + n;
        if input.len() < start + len {
            return Err(DecodeError::NeedMore);
        }
        let entries = params::parse_properties(&input[start..start + len])?;
        offset = start + len;
        entries
    } else {
        Vec::new()
    };

    let (status, payload) = if kind & STATUS != 0 {
        let (status, n) = varint::get(&input[offset..])?;
        offset += n;
        if !matches!(status, 0 | 3 | 4) {
            return Err(DecodeError::Invalid);
        }
        if !properties.is_empty() && status != 0 {
            return Err(DecodeError::Invalid);
        }
        (Some(status), None)
    } else {
        (None, Some(&input[offset..]))
    };

    let used = if payload.is_some() { input.len() } else { offset };
    Ok((
        ObjectDatagram {
            track_alias,
            group_id,
            object_id,
            publisher_priority,
            properties,
            payload,
            status,
            end_of_group: kind & END_OF_GROUP != 0,
        },
        used,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_zero_object_id() {
        let bytes = encode_datagram(7, 42, 0, Some(200), true, b"frame");
        let (datagram, used) = parse_datagram(&bytes).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(datagram.track_alias, 7);
        assert_eq!(datagram.group_id, 42);
        assert_eq!(datagram.object_id, 0);
        assert_eq!(datagram.publisher_priority, Some(200));
        assert_eq!(datagram.payload, Some(b"frame".as_slice()));
        assert!(datagram.end_of_group);
        assert!(datagram.properties.is_empty());
    }

    #[test]
    fn round_trip_nonzero_object_id_without_priority() {
        let bytes = encode_datagram(1, 2, 9, None, false, b"x");
        let (datagram, _) = parse_datagram(&bytes).unwrap();
        assert_eq!(datagram.object_id, 9);
        assert_eq!(datagram.publisher_priority, None);
        assert!(!datagram.end_of_group);
    }

    #[test]
    fn rejects_status_with_end_of_group() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, u64::from(STATUS | END_OF_GROUP));
        varint::put(&mut bytes, 1);
        varint::put(&mut bytes, 2);
        varint::put(&mut bytes, 3);
        assert!(parse_datagram(&bytes).is_err());
    }

    #[test]
    fn rejects_reserved_type_bits() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0x40);
        assert!(parse_datagram(&bytes).is_err());
    }

    #[test]
    fn needs_more_for_truncated_header() {
        let bytes = encode_datagram(1, 2, 3, Some(4), false, b"payload");
        assert!(parse_datagram(&bytes[..3]).is_err());
    }
    #[test]
    fn datagram_with_loc_timestamp() {
        let properties = crate::data::encode_loc_timestamp(123_456);
        let bytes = encode_datagram_with_properties(
            7,
            42,
            0,
            Some(200),
            true,
            &properties,
            b"frame",
        );
        let (datagram, _) = parse_datagram(&bytes).unwrap();
        assert_eq!(datagram.payload, Some(b"frame".as_slice()));
        assert_eq!(datagram.properties.len(), 1);
        assert_eq!(datagram.properties[0].kind, 0x10);
        assert_eq!(
            datagram.properties[0].value,
            crate::params::Value::VarInt(123_456)
        );
    }

}
