//! Subgroup data streams: header and object framing.

use crate::{DecodeError, DecodeResult, varint};

const PROPERTIES: u8 = 0x01;
const SUBGROUP_ID_MODE_MASK: u8 = 0x06;
const SUBGROUP_ID_MODE_EXPLICIT: u8 = 0x02 << 1;
const END_OF_GROUP: u8 = 0x08;
const REQUIRED_BIT: u8 = 0x10;
const DEFAULT_PRIORITY: u8 = 0x20;
const FIRST_OBJECT: u8 = 0x40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubgroupIdMode {
    Zero,
    FirstObject,
    Explicit,
}

/// A parsed subgroup stream header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubgroupHeader {
    pub track_alias: u64,
    pub group_id: u64,
    pub subgroup_id: Option<u64>,
    pub subgroup_id_mode: SubgroupIdMode,
    pub publisher_priority: Option<u8>,
    pub has_properties: bool,
    pub end_of_group: bool,
    pub first_object: bool,
}

impl SubgroupHeader {
    /// Resolve a mode-0b01 Subgroup ID to the first Object ID on the stream.
    pub fn resolved_subgroup_id(&self, first_object_id: u64) -> u64 {
        match self.subgroup_id_mode {
            SubgroupIdMode::Zero => 0,
            SubgroupIdMode::FirstObject => first_object_id,
            SubgroupIdMode::Explicit => self.subgroup_id.unwrap_or(0),
        }
    }
}

/// True when this data stream type carries a subgroup.
pub fn is_subgroup_type(kind: u64) -> bool {
    kind & u64::from(REQUIRED_BIT) != 0 && kind <= 0xFF
}

/// Padding stream type (Section 11.5.1).
pub const PADDING_STREAM_TYPE: u64 = 0x132B3E28;
/// Padding datagram type (Section 11.5.2).
pub const PADDING_DATAGRAM_TYPE: u64 = 0x132B3E29;

/// True when a unidirectional stream is a padding stream.
pub fn is_padding_stream(kind: u64) -> bool {
    kind == PADDING_STREAM_TYPE
}

/// True when a datagram starts with the padding datagram type.
pub fn is_padding_datagram(input: &[u8]) -> bool {
    matches!(varint::get(input), Ok((PADDING_DATAGRAM_TYPE, _)))
}

/// Encodes a padding stream: type followed by `len` zero bytes.
pub fn encode_padding_stream(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 8);
    varint::put(&mut out, PADDING_STREAM_TYPE);
    out.resize(out.len() + len, 0);
    out
}

/// Encodes a padding datagram: type followed by `len` zero bytes.
pub fn encode_padding_datagram(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 8);
    varint::put(&mut out, PADDING_DATAGRAM_TYPE);
    out.resize(out.len() + len, 0);
    out
}

pub fn parse_subgroup_header(input: &[u8]) -> DecodeResult<(SubgroupHeader, usize)> {
    let (kind, a) = varint::get(input)?;
    if kind > u64::from(u8::MAX) {
        return Err(DecodeError::Invalid);
    }
    let kind = kind as u8;
    if kind & REQUIRED_BIT == 0
        || kind & 0x80 != 0
        || kind & SUBGROUP_ID_MODE_MASK == SUBGROUP_ID_MODE_MASK
    {
        return Err(DecodeError::Invalid);
    }

    let (track_alias, b) = varint::get(&input[a..])?;
    let (group_id, c) = varint::get(&input[a + b..])?;
    let mut offset = a + b + c;

    let (subgroup_id, subgroup_id_mode) =
        if kind & SUBGROUP_ID_MODE_MASK == SUBGROUP_ID_MODE_EXPLICIT {
            let (id, n) = varint::get(&input[offset..])?;
            offset += n;
            (Some(id), SubgroupIdMode::Explicit)
        } else if kind & SUBGROUP_ID_MODE_MASK == 0 {
            (Some(0), SubgroupIdMode::Zero)
        } else {
            (None, SubgroupIdMode::FirstObject)
        };

    let publisher_priority = if kind & DEFAULT_PRIORITY != 0 {
        None
    } else {
        let priority = *input.get(offset).ok_or(crate::NeedMore)?;
        offset += 1;
        priority.into()
    };

    Ok((
        SubgroupHeader {
            track_alias,
            group_id,
            subgroup_id,
            subgroup_id_mode,
            publisher_priority,
            has_properties: kind & PROPERTIES != 0,
            end_of_group: kind & END_OF_GROUP != 0,
            first_object: kind & FIRST_OBJECT != 0,
        },
        offset,
    ))
}

/// Re-encodes a parsed subgroup header with a new Track Alias. The rest of the
/// stream (object fields and payloads) can be copied unchanged.
pub fn encode_subgroup_header_for(header: &SubgroupHeader, track_alias: u64) -> Vec<u8> {
    let mut kind = REQUIRED_BIT;
    if header.has_properties {
        kind |= PROPERTIES;
    }
    kind |= match header.subgroup_id_mode {
        SubgroupIdMode::Zero => 0,
        SubgroupIdMode::FirstObject => 1 << 1,
        SubgroupIdMode::Explicit => 2 << 1,
    };
    if header.end_of_group {
        kind |= END_OF_GROUP;
    }
    if header.first_object {
        kind |= FIRST_OBJECT;
    }
    if header.publisher_priority.is_none() {
        kind |= DEFAULT_PRIORITY;
    }

    let mut out = Vec::new();
    varint::put(&mut out, u64::from(kind));
    varint::put(&mut out, track_alias);
    varint::put(&mut out, header.group_id);
    if header.subgroup_id_mode == SubgroupIdMode::Explicit {
        varint::put(&mut out, header.subgroup_id.unwrap_or(0));
    }
    if let Some(priority) = header.publisher_priority {
        out.push(priority);
    }
    out
}

/// Encodes a one-object subgroup header with priority and end-of-group set.
pub fn encode_subgroup_header(
    track_alias: u64,
    group_id: u64,
    publisher_priority: u8,
    end_of_group: bool,
) -> Vec<u8> {
    encode_subgroup_header_with_properties(
        track_alias,
        group_id,
        publisher_priority,
        end_of_group,
        false,
    )
}

/// Encodes a subgroup header, optionally announcing an object property block.
pub fn encode_subgroup_header_with_properties(
    track_alias: u64,
    group_id: u64,
    publisher_priority: u8,
    end_of_group: bool,
    has_properties: bool,
) -> Vec<u8> {
    let mut kind = REQUIRED_BIT | FIRST_OBJECT;
    if end_of_group {
        kind |= END_OF_GROUP;
    }
    if has_properties {
        kind |= PROPERTIES;
    }

    let mut out = Vec::new();
    varint::put(&mut out, u64::from(kind));
    varint::put(&mut out, track_alias);
    varint::put(&mut out, group_id);
    out.push(publisher_priority);
    out
}

/// Encodes one object: ID delta, payload length, then the payload.
pub fn encode_object(object_id_delta: u64, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    varint::put(&mut out, object_id_delta);
    varint::put(&mut out, payload.len() as u64);
    out.extend_from_slice(payload);
    out
}

/// Encodes one object with a property block.
pub fn encode_object_with_properties(
    object_id_delta: u64,
    properties: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    varint::put(&mut out, object_id_delta);
    varint::put(&mut out, properties.len() as u64);
    out.extend_from_slice(properties);
    varint::put(&mut out, payload.len() as u64);
    out.extend_from_slice(payload);
    out
}

/// LOC Timestamp (type 0x10): microseconds on the publisher's clock.
pub fn encode_loc_timestamp(timestamp_us: u64) -> Vec<u8> {
    let mut out = Vec::new();
    varint::put(&mut out, 0x10);
    varint::put(&mut out, timestamp_us);
    out
}

/// The object header, decoded before the payload arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectHeader {
    pub object_id: u64,
    /// Bytes before the payload.
    pub header_len: usize,
    /// Payload length, or `None` for a status-only object.
    pub payload_len: Option<usize>,
    pub status: Option<u64>,
}

/// Decodes the object header; needs the header bytes and any properties, but
/// not the payload.
pub fn parse_object_header(
    input: &[u8],
    previous_object_id: Option<u64>,
    has_properties: bool,
) -> DecodeResult<ObjectHeader> {
    let (delta, a) = varint::get(input)?;
    let object_id = match previous_object_id {
        Some(id) => id
            .checked_add(delta)
            .and_then(|value| value.checked_add(1))
            .ok_or(DecodeError::Invalid)?,
        None => delta,
    };
    let mut offset = a;

    if has_properties {
        let (len, n) = varint::get(&input[offset..])?;
        let len = len as usize;
        if len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        if input.len() < offset + n + len {
            return Err(DecodeError::NeedMore);
        }
        offset += n + len;
    }

    let (payload_len, n) = varint::get(&input[offset..])?;
    offset += n;
    let payload_len = payload_len as usize;
    if payload_len == 0 {
        let (status, m) = varint::get(&input[offset..])?;
        offset += m;
        if !matches!(
            status,
            object_status::NORMAL | object_status::END_OF_GROUP | object_status::END_OF_TRACK
        ) {
            return Err(DecodeError::Invalid);
        }
        Ok(ObjectHeader {
            object_id,
            header_len: offset,
            payload_len: None,
            status: Some(status),
        })
    } else {
        Ok(ObjectHeader {
            object_id,
            header_len: offset,
            payload_len: Some(payload_len),
            status: None,
        })
    }
}

/// Object Status values from draft-22, Section 11.1.1.
pub mod object_status {
    pub const NORMAL: u64 = 0x0;
    pub const END_OF_GROUP: u64 = 0x3;
    pub const END_OF_TRACK: u64 = 0x4;
}

/// One decoded object. `payload` is `None` for objects carrying only a status;
/// `status` is `None` for a Normal object with a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object<'a> {
    pub object_id: u64,
    pub payload: Option<&'a [u8]>,
    pub properties: Vec<crate::params::Entry>,
    pub status: Option<u64>,
}

/// Decodes one object from the start of `input`.
///
/// Returns the object and the number of bytes consumed.
pub fn parse_object<'a>(
    input: &'a [u8],
    previous_object_id: Option<u64>,
    has_properties: bool,
) -> DecodeResult<(Object<'a>, usize)> {
    let (delta, a) = varint::get(input)?;
    let object_id = match previous_object_id {
        Some(id) => id
            .checked_add(delta)
            .and_then(|value| value.checked_add(1))
            .ok_or(DecodeError::Invalid)?,
        None => delta,
    };
    let mut offset = a;

    let mut properties = Vec::new();
    if has_properties {
        let (len, n) = varint::get(&input[offset..])?;
        let len = len as usize;
        if len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        if input.len() < offset + n + len {
            return Err(DecodeError::NeedMore);
        }
        properties = crate::params::parse_properties(&input[offset + n..offset + n + len])?;
        offset += n + len;
    }

    let (payload_len, n) = varint::get(&input[offset..])?;
    let payload_len = payload_len as usize;
    offset += n;

    if payload_len == 0 {
        let (status, status_len) = varint::get(&input[offset..])?;
        offset += status_len;
        if !matches!(
            status,
            object_status::NORMAL | object_status::END_OF_GROUP | object_status::END_OF_TRACK
        ) {
            return Err(DecodeError::Invalid);
        }
        if !properties.is_empty() && status != object_status::NORMAL {
            return Err(DecodeError::Invalid);
        }
        return Ok((
            Object {
                object_id,
                payload: None,
                properties,
                status: Some(status),
            },
            offset,
        ));
    }

    if input.len() < offset + payload_len {
        return Err(DecodeError::NeedMore);
    }
    let payload = &input[offset..offset + payload_len];
    offset += payload_len;
    Ok((
        Object {
            object_id,
            payload: Some(payload),
            properties,
            status: None,
        },
        offset,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_variants() {
        // Explicit subgroup id, properties, end of group, first object, priority present.
        let mut stream = Vec::new();
        varint::put(&mut stream, 0x5D);
        varint::put(&mut stream, 9);
        varint::put(&mut stream, 4);
        varint::put(&mut stream, 2);
        stream.push(128);
        let (header, consumed) = parse_subgroup_header(&stream).unwrap();
        assert_eq!(consumed, stream.len());
        assert_eq!(header.track_alias, 9);
        assert_eq!(header.group_id, 4);
        assert_eq!(header.subgroup_id, Some(2));
        assert_eq!(header.publisher_priority, Some(128));
        assert!(header.has_properties);
        assert!(header.end_of_group);

        // Subgroup id = first object id, default priority omitted: no id or priority field.
        let mut stream = Vec::new();
        varint::put(&mut stream, 0x32);
        varint::put(&mut stream, 1);
        varint::put(&mut stream, 5);
        let (header, consumed) = parse_subgroup_header(&stream).unwrap();
        assert_eq!(consumed, stream.len());
        assert_eq!(header.subgroup_id, None);
        assert_eq!(header.publisher_priority, None);
        assert!(!header.end_of_group);
    }

    #[test]
    fn object_with_properties() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0); // object id delta
        varint::put(&mut bytes, 2); // properties length
        bytes.extend_from_slice(&[0x02, 0x07]); // type 2 (varint), value 7
        varint::put(&mut bytes, 3); // payload length
        bytes.extend_from_slice(b"abc");

        let (object, consumed) = parse_object(&bytes, None, true).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(object.object_id, 0);
        assert_eq!(object.payload, Some(&b"abc"[..]));
        assert_eq!(object.properties.len(), 1);
        assert_eq!(object.properties[0].value, crate::params::Value::VarInt(7));
    }

    #[test]
    fn status_only_object() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 4); // object id (first object, absolute)
        varint::put(&mut bytes, 0); // payload length 0 means a status follows
        varint::put(&mut bytes, 3); // status code
        let (object, consumed) = parse_object(&bytes, None, false).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(object.object_id, 4);
        assert_eq!(object.payload, None);
    }

    #[test]
    fn object_id_deltas() {
        let first_bytes = encode_object(0, b"a");
        let (first, first_len) = parse_object(&first_bytes, None, false).unwrap();
        assert_eq!(first.object_id, 0);
        let rest = encode_object(2, b"b");
        let (second, second_len) = parse_object(&rest, Some(0), false).unwrap();
        assert_eq!(second.object_id, 3);
        assert_eq!(second.payload, Some(&b"b"[..]));
        assert_eq!(first_len + second_len, 6);
    }

    #[test]
    fn object_header_before_payload() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0); // object id delta
        varint::put(&mut bytes, 4096); // payload length
        let header = parse_object_header(&bytes, None, false).unwrap();
        assert_eq!(header.object_id, 0);
        assert_eq!(header.payload_len, Some(4096));
        assert_eq!(header.header_len, bytes.len());
    }

    #[test]
    fn partial_object_needs_more() {
        let bytes = encode_object(0, b"hello");
        assert_eq!(
            parse_object(&bytes[..3], None, false),
            Err(DecodeError::NeedMore)
        );
    }

    #[test]
    fn header_and_object_roundtrip() {
        let mut stream = encode_subgroup_header(7, 42, 128, true);
        let header_len = stream.len();
        stream.extend_from_slice(&encode_object(0, b"hello"));

        let (header, parsed_header_len) = parse_subgroup_header(&stream).unwrap();
        assert_eq!(parsed_header_len, header_len);
        assert_eq!(header.track_alias, 7);
        assert_eq!(header.group_id, 42);
        assert_eq!(header.publisher_priority, Some(128));
        assert!(!header.has_properties);

        let (object, consumed) = parse_object(&stream[header_len..], None, false).unwrap();
        assert_eq!(object.object_id, 0);
        assert_eq!(object.payload, Some(&b"hello"[..]));
        assert_eq!(consumed, stream.len() - header_len);
    }
    #[test]
    fn loc_timestamp_object_roundtrip() {
        let properties = encode_loc_timestamp(123_456);
        let mut bytes = encode_subgroup_header_with_properties(1, 2, 128, true, true);
        bytes.extend(encode_object_with_properties(0, &properties, b"frame"));

        let (header, used) = parse_subgroup_header(&bytes).unwrap();
        assert!(header.has_properties);
        let (object, _) = parse_object(&bytes[used..], None, true).unwrap();
        assert_eq!(object.payload, Some(b"frame".as_slice()));
        assert_eq!(object.properties.len(), 1);
        assert_eq!(object.properties[0].kind, 0x10);
        assert_eq!(
            object.properties[0].value,
            crate::params::Value::VarInt(123_456)
        );
    }

    #[test]
    fn end_of_group_status_is_exposed() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0); // object id delta
        varint::put(&mut bytes, 0); // payload length: status follows
        varint::put(&mut bytes, object_status::END_OF_GROUP);
        let (object, used) = parse_object(&bytes, None, false).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(object.status, Some(object_status::END_OF_GROUP));
        assert!(object.payload.is_none());
    }

    #[test]
    fn first_object_subgroup_id_mode() {
        let mut bytes = Vec::new();
        varint::put(
            &mut bytes,
            u64::from(REQUIRED_BIT | FIRST_OBJECT | (1 << 1)),
        );
        varint::put(&mut bytes, 7);
        varint::put(&mut bytes, 9);
        bytes.push(128);
        let (header, _) = parse_subgroup_header(&bytes).unwrap();
        assert_eq!(header.subgroup_id_mode, SubgroupIdMode::FirstObject);
        assert_eq!(header.subgroup_id, None);
        assert_eq!(header.resolved_subgroup_id(42), 42);
    }

    #[test]
    fn unknown_object_status_is_invalid() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 0);
        varint::put(&mut bytes, 0);
        varint::put(&mut bytes, 5);
        assert_eq!(
            parse_object_header(&bytes, None, false),
            Err(DecodeError::Invalid)
        );
    }

    #[test]
    fn padding_stream_and_datagram_are_recognised() {
        let stream = encode_padding_stream(16);
        let (kind, _) = varint::get(&stream).unwrap();
        assert!(is_padding_stream(kind));
        assert_eq!(&stream[stream.len() - 16..], &[0u8; 16]);

        let datagram = encode_padding_datagram(4);
        assert!(is_padding_datagram(&datagram));
        assert!(!is_padding_datagram(&[0x00]));
    }
    #[test]
    fn subgroup_header_can_be_rewritten_for_another_alias() {
        let mut bytes = Vec::new();
        varint::put(
            &mut bytes,
            u64::from(REQUIRED_BIT | FIRST_OBJECT | END_OF_GROUP | PROPERTIES),
        );
        varint::put(&mut bytes, 7);
        varint::put(&mut bytes, 42);
        bytes.push(200);
        bytes.extend_from_slice(b"objects");
        let (header, header_len) = parse_subgroup_header(&bytes).unwrap();
        let rewritten = encode_subgroup_header_for(&header, 99);
        let (parsed, _) = parse_subgroup_header(&rewritten).unwrap();
        assert_eq!(parsed.track_alias, 99);
        assert_eq!(parsed.group_id, 42);
        assert_eq!(parsed.publisher_priority, Some(200));
        assert!(parsed.first_object);
        assert!(parsed.end_of_group);
        assert!(parsed.has_properties);
        assert_eq!(&bytes[header_len..], b"objects");
    }
}
