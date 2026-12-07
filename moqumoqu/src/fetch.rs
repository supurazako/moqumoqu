//! FETCH data streams: the fetch header and the objects that follow it.

use crate::{DecodeError, DecodeResult, NeedMore, varint};

const FETCH_HEADER_TYPE: u64 = 0x05;
const SUBGROUP_MODE_MASK: u8 = 0x03;
const OBJECT_ID_PRESENT: u8 = 0x04;
const GROUP_ID_PRESENT: u8 = 0x08;
const PRIORITY_PRESENT: u8 = 0x10;
const PROPERTIES_PRESENT: u8 = 0x20;
const DATAGRAM: u8 = 0x40;

const END_OF_NON_EXISTENT_RANGE: u64 = 0x8C;
const END_OF_UNKNOWN_RANGE: u64 = 0x10C;
const END_OF_TIMED_OUT_RANGE: u64 = 0x20C;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchHeader {
    pub request_id: u64,
}

/// Encodes the FETCH stream type (`0x05`) and request ID.
pub fn encode_fetch_header(request_id: u64) -> Vec<u8> {
    let mut out = Vec::new();
    varint::put(&mut out, FETCH_HEADER_TYPE);
    varint::put(&mut out, request_id);
    out
}

/// One object to write on a FETCH stream.
pub struct FetchObjectInput<'a> {
    pub group_id: u64,
    pub object_id: u64,
    pub subgroup_id: Option<u64>,
    pub publisher_priority: u8,
    pub properties: &'a [u8],
    pub payload: &'a [u8],
    /// Set the Datagram bit (0x40); the Subgroup ID is then absent.
    pub datagram: bool,
}

/// Encodes one FETCH object against `previous`. Returns the bytes and the new
/// context. Group IDs must ascend (or descend when `descending` is true).
pub fn encode_fetch_object(
    input: FetchObjectInput<'_>,
    previous: Option<&FetchContext>,
    descending: bool,
) -> Result<(Vec<u8>, FetchContext), crate::InvalidData> {
    let mut flags = PRIORITY_PRESENT;
    if input.datagram {
        flags |= DATAGRAM;
    } else if input.subgroup_id.is_some() {
        flags |= 0x03; // explicit Subgroup ID
    }
    if !input.properties.is_empty() {
        flags |= PROPERTIES_PRESENT;
    }

    let same_group = previous.is_some_and(|p| p.group_id == input.group_id);
    if previous.is_none() || !same_group {
        flags |= GROUP_ID_PRESENT | OBJECT_ID_PRESENT;
    } else {
        flags |= OBJECT_ID_PRESENT;
    }

    let mut out = Vec::new();
    varint::put(&mut out, u64::from(flags));
    if flags & GROUP_ID_PRESENT != 0 {
        let delta = match previous {
            None => input.group_id,
            Some(p) if descending => p
                .group_id
                .checked_sub(input.group_id)
                .and_then(|value| value.checked_sub(1))
                .ok_or(crate::InvalidData)?,
            Some(p) => input
                .group_id
                .checked_sub(p.group_id)
                .and_then(|value| value.checked_sub(1))
                .ok_or(crate::InvalidData)?,
        };
        varint::put(&mut out, delta);
    }
    if flags & 0x03 == 0x03 {
        varint::put(&mut out, input.subgroup_id.unwrap_or(0));
    }
    if flags & OBJECT_ID_PRESENT != 0 {
        let delta = match previous {
            None => input.object_id,
            Some(_) if flags & GROUP_ID_PRESENT != 0 => input.object_id,
            Some(p) => input
                .object_id
                .checked_sub(p.object_id)
                .ok_or(crate::InvalidData)?,
        };
        varint::put(&mut out, delta);
    }
    out.push(input.publisher_priority);
    if flags & PROPERTIES_PRESENT != 0 {
        varint::put(&mut out, input.properties.len() as u64);
        out.extend_from_slice(input.properties);
    }
    varint::put(&mut out, input.payload.len() as u64);
    out.extend_from_slice(input.payload);

    Ok((
        out,
        FetchContext {
            group_id: input.group_id,
            subgroup_id: if input.datagram { None } else { Some(0) },
            object_id: input.object_id,
            publisher_priority: Some(input.publisher_priority),
        },
    ))
}

/// Reads the stream type (`0x05`) and request ID at the start of a FETCH stream.
pub fn parse_fetch_header(input: &[u8]) -> DecodeResult<(FetchHeader, usize)> {
    let (kind, a) = varint::get(input)?;
    if kind != FETCH_HEADER_TYPE {
        return Err(DecodeError::Invalid);
    }
    let (request_id, b) = varint::get(&input[a..])?;
    Ok((FetchHeader { request_id }, a + b))
}

/// What the next FETCH object is encoded against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchContext {
    pub group_id: u64,
    pub subgroup_id: Option<u64>,
    pub object_id: u64,
    pub publisher_priority: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchObject<'a> {
    Object {
        group_id: u64,
        subgroup_id: Option<u64>,
        object_id: u64,
        publisher_priority: u8,
        properties: &'a [u8],
        payload: &'a [u8],
        datagram: bool,
    },
    EndOfRange {
        kind: u64,
        group_id: u64,
        object_id: u64,
    },
}

/// Decodes one FETCH object or End-of-Range marker.
///
/// `previous` is the context returned with the previous object. Ascending group
/// order is assumed, which is what the demo's FETCH requests use.
pub fn parse_fetch_object<'a>(
    input: &'a [u8],
    previous: Option<&FetchContext>,
) -> DecodeResult<(FetchObject<'a>, FetchContext, usize)> {
    parse_fetch_object_with_order(input, previous, false)
}

/// Decodes one FETCH object with the requested Group Order. `descending`
/// reverses the Group ID delta direction.
pub fn parse_fetch_object_with_order<'a>(
    input: &'a [u8],
    previous: Option<&FetchContext>,
    descending: bool,
) -> DecodeResult<(FetchObject<'a>, FetchContext, usize)> {
    let (flags_raw, a) = varint::get(input)?;
    if matches!(
        flags_raw,
        END_OF_NON_EXISTENT_RANGE | END_OF_UNKNOWN_RANGE | END_OF_TIMED_OUT_RANGE
    ) {
        let (group_id, b) = varint::get(&input[a..])?;
        let (object_id, c) = varint::get(&input[a + b..])?;
        let context = FetchContext {
            group_id,
            subgroup_id: previous.and_then(|p| p.subgroup_id),
            object_id,
            publisher_priority: previous.and_then(|p| p.publisher_priority),
        };
        return Ok((
            FetchObject::EndOfRange {
                kind: flags_raw,
                group_id,
                object_id,
            },
            context,
            a + b + c,
        ));
    }

    if flags_raw > u64::from(u8::MAX) {
        return Err(DecodeError::NeedMore);
    }
    if flags_raw >= 128 {
        // Values 128-255 are reserved for range markers; only the three
        // values above are defined.
        return Err(DecodeError::Invalid);
    }
    let flags = flags_raw as u8;
    let subgroup_mode = flags & SUBGROUP_MODE_MASK;
    let has_object_id = flags & OBJECT_ID_PRESENT != 0;
    let has_group_id = flags & GROUP_ID_PRESENT != 0;
    let has_priority = flags & PRIORITY_PRESENT != 0;
    let has_properties = flags & PROPERTIES_PRESENT != 0;
    let is_datagram = flags & DATAGRAM != 0;

    if previous.is_none() && (!has_object_id || !has_group_id || !has_priority) {
        return Err(DecodeError::Invalid);
    }

    let mut offset = a;

    let group_id = if has_group_id {
        let (delta, n) = varint::get(&input[offset..])?;
        offset += n;
        match previous {
            None => delta,
            Some(p) if descending => p
                .group_id
                .checked_sub(delta.checked_add(1).ok_or(DecodeError::Invalid)?)
                .ok_or(DecodeError::Invalid)?,
            Some(p) => p
                .group_id
                .checked_add(delta)
                .and_then(|value| value.checked_add(1))
                .ok_or(DecodeError::Invalid)?,
        }
    } else {
        previous.ok_or(NeedMore)?.group_id
    };

    let subgroup_id = if is_datagram {
        None
    } else {
        match subgroup_mode {
            0 => Some(0),
            1 => Some(
                previous
                    .and_then(|p| p.subgroup_id)
                    .ok_or(DecodeError::Invalid)?,
            ),
            2 => Some(
                previous
                    .and_then(|p| p.subgroup_id)
                    .and_then(|id| id.checked_add(1))
                    .ok_or(DecodeError::Invalid)?,
            ),
            3 => {
                let (id, n) = varint::get(&input[offset..])?;
                offset += n;
                Some(id)
            }
            _ => unreachable!("two-bit mode"),
        }
    };

    let object_id = if has_object_id {
        let (delta, n) = varint::get(&input[offset..])?;
        offset += n;
        match previous {
            None => delta,
            Some(_) if has_group_id => delta,
            Some(p) => p.object_id.checked_add(delta).ok_or(DecodeError::Invalid)?,
        }
    } else {
        previous
            .ok_or(NeedMore)?
            .object_id
            .checked_add(1)
            .ok_or(DecodeError::Invalid)?
    };

    let publisher_priority = if has_priority {
        let priority = *input.get(offset).ok_or(NeedMore)?;
        offset += 1;
        priority
    } else {
        previous
            .and_then(|p| p.publisher_priority)
            .ok_or(DecodeError::Invalid)?
    };

    let properties = if has_properties {
        let (len, n) = varint::get(&input[offset..])?;
        offset += n;
        let len = len as usize;
        if len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        if input.len() < offset + len {
            return Err(DecodeError::NeedMore);
        }
        let properties = &input[offset..offset + len];
        offset += len;
        properties
    } else {
        &[]
    };

    let (payload_len, n) = varint::get(&input[offset..])?;
    offset += n;
    let payload_len = payload_len as usize;
    if input.len() < offset + payload_len {
        return Err(DecodeError::NeedMore);
    }
    let payload = &input[offset..offset + payload_len];
    offset += payload_len;

    let context = FetchContext {
        group_id,
        subgroup_id,
        object_id,
        publisher_priority: Some(publisher_priority),
    };
    Ok((
        FetchObject::Object {
            group_id,
            subgroup_id,
            object_id,
            publisher_priority,
            properties,
            payload,
            datagram: is_datagram,
        },
        context,
        offset,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_object(
        bytes: &mut Vec<u8>,
        flags: u8,
        group: Option<u64>,
        subgroup: Option<u64>,
        object: Option<u64>,
        priority: Option<u8>,
        payload: &[u8],
    ) {
        varint::put(bytes, u64::from(flags));
        if let Some(group) = group {
            varint::put(bytes, group);
        }
        if let Some(subgroup) = subgroup {
            varint::put(bytes, subgroup);
        }
        if let Some(object) = object {
            varint::put(bytes, object);
        }
        if let Some(priority) = priority {
            bytes.push(priority);
        }
        varint::put(bytes, payload.len() as u64);
        bytes.extend_from_slice(payload);
    }

    #[test]
    fn header_roundtrip() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, FETCH_HEADER_TYPE);
        varint::put(&mut bytes, 7);
        let (header, used) = parse_fetch_header(&bytes).unwrap();
        assert_eq!(header.request_id, 7);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn first_object() {
        let mut bytes = Vec::new();
        push_object(
            &mut bytes,
            SUBGROUP_MODE_MASK | OBJECT_ID_PRESENT | GROUP_ID_PRESENT | PRIORITY_PRESENT,
            Some(10),
            Some(0),
            Some(0),
            Some(128),
            b"abc",
        );
        let (object, context, used) = parse_fetch_object(&bytes, None).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(context.group_id, 10);
        assert_eq!(context.object_id, 0);
        match object {
            FetchObject::Object {
                group_id,
                subgroup_id,
                object_id,
                publisher_priority,
                properties,
                payload,
                datagram,
            } => {
                assert_eq!(group_id, 10);
                assert_eq!(subgroup_id, Some(0));
                assert_eq!(object_id, 0);
                assert_eq!(publisher_priority, 128);
                assert!(properties.is_empty());
                assert!(!datagram);
                assert_eq!(payload, b"abc");
            }
            _ => panic!("expected object"),
        }
    }

    #[test]
    fn next_object_in_same_group() {
        let first = FetchContext {
            group_id: 10,
            subgroup_id: Some(0),
            object_id: 0,
            publisher_priority: Some(128),
        };
        let mut bytes = Vec::new();
        // Subgroup prior (1), object ID present (0x04), no group/priority.
        push_object(
            &mut bytes,
            0x01 | OBJECT_ID_PRESENT,
            None,
            None,
            Some(1),
            None,
            b"x",
        );
        let (object, context, _) = parse_fetch_object(&bytes, Some(&first)).unwrap();
        assert_eq!(context.group_id, 10);
        assert_eq!(context.object_id, 1);
        match object {
            FetchObject::Object {
                object_id,
                publisher_priority,
                payload,
                ..
            } => {
                assert_eq!(object_id, 1);
                assert_eq!(publisher_priority, 128);
                assert_eq!(payload, b"x");
            }
            _ => panic!("expected object"),
        }
    }

    #[test]
    fn end_of_range_marker() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, END_OF_UNKNOWN_RANGE);
        varint::put(&mut bytes, 10);
        varint::put(&mut bytes, 5);
        let (object, context, _) = parse_fetch_object(&bytes, None).unwrap();
        assert_eq!(context.group_id, 10);
        assert_eq!(context.object_id, 5);
        assert!(matches!(
            object,
            FetchObject::EndOfRange {
                kind: END_OF_UNKNOWN_RANGE,
                ..
            }
        ));
    }

    #[test]
    fn first_object_needs_explicit_fields() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, u64::from(SUBGROUP_MODE_MASK));
        assert!(parse_fetch_object(&bytes, None).is_err());
    }
    #[test]
    fn descending_group_delta() {
        let first = FetchContext {
            group_id: 10,
            subgroup_id: Some(0),
            object_id: 0,
            publisher_priority: Some(128),
        };
        let mut bytes = Vec::new();
        // Group delta (0x08), object ID (0x04), priority (0x10).
        push_object(
            &mut bytes,
            0x08 | OBJECT_ID_PRESENT | PRIORITY_PRESENT,
            Some(1),
            None,
            Some(0),
            Some(128),
            b"x",
        );
        let (object, context, _) =
            parse_fetch_object_with_order(&bytes, Some(&first), true).unwrap();
        assert_eq!(context.group_id, 8);
        assert_eq!(context.object_id, 0);
        assert!(matches!(object, FetchObject::Object { group_id: 8, .. }));
    }

    #[test]
    fn rejects_unknown_range_flags() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0x80);
        assert!(parse_fetch_object(&bytes, None).is_err());
    }

    #[test]
    fn fetch_objects_encode_ascending() {
        let first = FetchObjectInput {
            group_id: 10,
            object_id: 0,
            subgroup_id: None,
            publisher_priority: 200,
            properties: &[],
            payload: b"a",
            datagram: true,
        };
        let (bytes, context) = encode_fetch_object(first, None, false).unwrap();
        let (object, parsed_context, used) = parse_fetch_object(&bytes, None).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(parsed_context, context);
        assert!(matches!(
            object,
            FetchObject::Object {
                group_id: 10,
                object_id: 0,
                payload: b"a",
                ..
            }
        ));

        let same_group = FetchObjectInput {
            group_id: 10,
            object_id: 1,
            subgroup_id: None,
            publisher_priority: 200,
            properties: &[],
            payload: b"b",
            datagram: true,
        };
        let (bytes, context) = encode_fetch_object(same_group, Some(&context), false).unwrap();
        let (object, parsed_context, _) =
            parse_fetch_object(&bytes, Some(&parsed_context)).unwrap();
        assert_eq!(parsed_context, context);
        assert!(matches!(
            object,
            FetchObject::Object {
                group_id: 10,
                object_id: 1,
                ..
            }
        ));

        let next_group = FetchObjectInput {
            group_id: 11,
            object_id: 0,
            subgroup_id: None,
            publisher_priority: 200,
            properties: &[],
            payload: b"c",
            datagram: true,
        };
        let (bytes, _) = encode_fetch_object(next_group, Some(&context), false).unwrap();
        let (object, _, _) = parse_fetch_object(&bytes, Some(&parsed_context)).unwrap();
        assert!(matches!(
            object,
            FetchObject::Object {
                group_id: 11,
                object_id: 0,
                ..
            }
        ));
    }

    #[test]
    fn fetch_object_rejects_descending_groups_in_ascending_mode() {
        let context = FetchContext {
            group_id: 10,
            subgroup_id: None,
            object_id: 0,
            publisher_priority: Some(200),
        };
        let input = FetchObjectInput {
            group_id: 9,
            object_id: 0,
            subgroup_id: None,
            publisher_priority: 200,
            properties: &[],
            payload: b"x",
            datagram: true,
        };
        assert!(encode_fetch_object(input, Some(&context), false).is_err());
    }
    #[test]
    fn fetch_object_exposes_properties_and_datagram_flag() {
        let properties = crate::params::encode_properties(&[crate::params::Entry {
            kind: 0x10,
            value: crate::params::Value::VarInt(42),
        }])
        .unwrap();
        let input = FetchObjectInput {
            group_id: 3,
            object_id: 0,
            subgroup_id: None,
            publisher_priority: 200,
            properties: &properties,
            payload: b"payload",
            datagram: true,
        };
        let (bytes, _) = encode_fetch_object(input, None, false).unwrap();
        let (object, _, _) = parse_fetch_object(&bytes, None).unwrap();
        match object {
            FetchObject::Object {
                properties: parsed,
                payload,
                datagram,
                ..
            } => {
                assert_eq!(parsed, properties);
                assert_eq!(payload, b"payload");
                assert!(datagram);
            }
            _ => panic!("expected object"),
        }
    }
}
