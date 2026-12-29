//! Control message parameters and track/object properties.
//!
//! Both are lists of key-value pairs whose types are delta-encoded: each entry
//! stores the difference from the previous entry's type.

use crate::{DecodeError, DecodeResult, NeedMore, varint};

pub const OBJECT_DELIVERY_TIMEOUT: u64 = 0x02;
pub const AUTHORIZATION_TOKEN: u64 = 0x03;
pub const RENDEZVOUS_TIMEOUT: u64 = 0x04;
pub const SUBGROUP_DELIVERY_TIMEOUT: u64 = 0x06;
pub const LARGEST_OBJECT: u64 = 0x09;
pub const FILL_TIMEOUT: u64 = 0x0A;
pub const FORWARD: u64 = 0x10;
pub const SUBSCRIBER_PRIORITY: u64 = 0x20;
pub const LOCATION_FILTER: u64 = 0x21;
pub const GROUP_ORDER: u64 = 0x22;
pub const FILL_PARAMETERS: u64 = 0x23;
pub const SWITCH_FROM: u64 = 0x24;
pub const SUBGROUP_FILTER: u64 = 0x25;
pub const OBJECT_ID_FILTER: u64 = 0x26;
pub const PRIORITY_FILTER: u64 = 0x27;
pub const OBJECT_PROPERTY_FILTER: u64 = 0x28;
pub const TRACK_PROPERTY_FILTER: u64 = 0x29;
pub const TRACK_NAMESPACE_PREFIX: u64 = 0x34;
pub const INCLUDE_PROPERTIES: u64 = 0x35;

/// An inclusive range in a Range Filter. `end` is `None` for an open range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: u64,
    pub end: Option<u64>,
}

impl Range {
    pub fn contains(&self, value: u64) -> bool {
        value >= self.start && self.end.is_none_or(|end| value <= end)
    }
}

/// A draft-22 Range Filter (types 0x25-0x29).
///
/// Filters with the same `set_id` are ANDed; different sets are ORed. This
/// type only represents one parameter; combining sets is the publisher's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeFilter {
    pub set_id: u8,
    pub property_type: Option<u64>,
    pub ranges: Vec<Range>,
}

impl RangeFilter {
    /// Builds a filter, checking that ranges ascend and only the last is open.
    pub fn new(
        set_id: u8,
        property_type: Option<u64>,
        ranges: Vec<Range>,
    ) -> Result<Self, crate::InvalidData> {
        let mut previous_end = 0u64;
        for (index, range) in ranges.iter().enumerate() {
            if range.start < previous_end {
                return Err(crate::InvalidData);
            }
            match range.end {
                Some(end) if end >= range.start => previous_end = end,
                Some(_) => return Err(crate::InvalidData),
                None if index + 1 == ranges.len() => {}
                None => return Err(crate::InvalidData),
            }
        }
        if property_type.is_some_and(|kind| kind % 2 != 0) {
            return Err(crate::InvalidData);
        }
        Ok(Self {
            set_id,
            property_type,
            ranges,
        })
    }

    /// True when `value` falls in any of this filter's ranges.
    pub fn matches(&self, value: u64) -> bool {
        self.ranges.iter().any(|range| range.contains(value))
    }

    /// Encodes the parameter value body: SetID, optional Property Type, then
    /// delta-encoded ranges. The parameter Type and Length are not included.
    pub fn encode_body(&self) -> Result<Vec<u8>, crate::InvalidData> {
        if self.property_type.is_some_and(|kind| kind % 2 != 0) {
            return Err(crate::InvalidData);
        }
        let mut out = Vec::new();
        out.push(self.set_id);
        if let Some(property_type) = self.property_type {
            varint::put(&mut out, property_type);
        }
        let mut previous_end = 0u64;
        for (index, range) in self.ranges.iter().enumerate() {
            let start_delta = range
                .start
                .checked_sub(previous_end)
                .ok_or(crate::InvalidData)?;
            varint::put(&mut out, start_delta);
            match range.end {
                Some(end) => {
                    let end_delta = end.checked_sub(range.start).ok_or(crate::InvalidData)?;
                    varint::put(&mut out, end_delta);
                    previous_end = end;
                }
                None if index + 1 == self.ranges.len() => {}
                None => return Err(crate::InvalidData),
            }
        }
        Ok(out)
    }

    /// Decodes a non-empty parameter value body for `kind`.
    pub fn parse_body(kind: u64, input: &[u8]) -> DecodeResult<Self> {
        let has_property = matches!(kind, OBJECT_PROPERTY_FILTER | TRACK_PROPERTY_FILTER);
        let set_id = *input.first().ok_or(NeedMore)?;
        let mut offset = 1;
        let property_type = if has_property {
            let (property_type, n) = varint::get(&input[offset..])?;
            offset += n;
            Some(property_type)
        } else {
            None
        };
        let mut ranges = Vec::new();
        let mut previous_end = 0u64;
        while offset < input.len() {
            let (start_delta, a) = varint::get(&input[offset..])?;
            offset += a;
            let start = previous_end
                .checked_add(start_delta)
                .ok_or(DecodeError::Invalid)?;
            let end = if offset < input.len() {
                let (end_delta, b) = varint::get(&input[offset..])?;
                offset += b;
                let end = start.checked_add(end_delta).ok_or(DecodeError::Invalid)?;
                previous_end = end;
                Some(end)
            } else {
                None
            };
            ranges.push(Range { start, end });
        }
        if property_type.is_some_and(|kind| kind % 2 != 0) {
            return Err(DecodeError::Invalid);
        }
        Ok(Self {
            set_id,
            property_type,
            ranges,
        })
    }
}

/// The decoded wire value of a parameter or property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    VarInt(u64),
    Uint8(u8),
    Bytes(Vec<u8>),
    Location {
        group: u64,
        object: u64,
    },
    Filter {
        kind: u64,
        fields: Vec<u64>,
    },
    RangeFilter(RangeFilter),
    Namespace(Vec<Vec<u8>>),
    /// A length-prefixed value of length zero, which removes a filter.
    Empty,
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
    RangeFilter,
    Namespace,
}

fn shape(kind: u64) -> Shape {
    match kind {
        FORWARD | SUBSCRIBER_PRIORITY | GROUP_ORDER | INCLUDE_PROPERTIES => Shape::Uint8,
        LARGEST_OBJECT => Shape::Location,
        LOCATION_FILTER => Shape::Filter,
        TRACK_NAMESPACE_PREFIX => Shape::Namespace,
        SUBGROUP_FILTER
        | OBJECT_ID_FILTER
        | PRIORITY_FILTER
        | OBJECT_PROPERTY_FILTER
        | TRACK_PROPERTY_FILTER => Shape::RangeFilter,
        SWITCH_FROM => Shape::Bytes,
        _ if kind.is_multiple_of(2) => Shape::VarInt,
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
            let len = crate::to_usize(len)?;
            if len > u16::MAX as usize {
                return Err(DecodeError::Invalid);
            }
            let bytes = crate::take(input, a, len)?;
            Ok((Value::Bytes(bytes.to_vec()), a + len))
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
            let mut values = Vec::with_capacity(fields);
            for _ in 0..fields {
                let (value, len) = varint::get(&input[consumed..])?;
                consumed += len;
                values.push(value);
            }
            Ok((
                Value::Filter {
                    kind: filter,
                    fields: values,
                },
                consumed,
            ))
        }
        Shape::RangeFilter => {
            let (len, a) = varint::get(input)?;
            let len = crate::to_usize(len)?;
            if len > u16::MAX as usize {
                return Err(DecodeError::Invalid);
            }
            let body = crate::take(input, a, len)?;
            if len == 0 {
                return Ok((Value::Empty, a));
            }
            let filter = RangeFilter::parse_body(kind, body)?;
            Ok((Value::RangeFilter(filter), a + len))
        }
        Shape::Namespace => {
            let (count, a) = varint::get(input)?;
            let mut consumed = a;
            let mut fields = Vec::new();
            for _ in 0..count {
                let (len, b) = varint::get(&input[consumed..])?;
                consumed += b;
                let len = crate::to_usize(len)?;
                let field = crate::take(input, consumed, len)?;
                fields.push(field.to_vec());
                consumed += len;
            }
            Ok((Value::Namespace(fields), consumed))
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
        let kind = previous_type
            .checked_add(delta)
            .ok_or(DecodeError::Invalid)?;
        let (value, b) = parse_value(&input[offset + a..], kind)?;
        offset += a + b;
        previous_type = kind;
        entries.push(Entry { kind, value });
    }
    Ok((entries, offset))
}

fn encode_value(out: &mut Vec<u8>, value: &Value) -> Result<(), crate::InvalidData> {
    match value {
        Value::VarInt(value) => varint::put(out, *value),
        Value::Uint8(value) => out.push(*value),
        Value::Bytes(bytes) => {
            varint::put(out, bytes.len() as u64);
            out.extend_from_slice(bytes);
        }
        Value::Location { group, object } => {
            varint::put(out, *group);
            varint::put(out, *object);
        }
        Value::Filter { kind, fields } => {
            varint::put(out, *kind);
            for field in fields {
                varint::put(out, *field);
            }
        }
        Value::RangeFilter(filter) => {
            let body = filter.encode_body()?;
            varint::put(out, body.len() as u64);
            out.extend_from_slice(&body);
        }
        Value::Namespace(fields) => {
            varint::put(out, fields.len() as u64);
            for field in fields {
                varint::put(out, field.len() as u64);
                out.extend_from_slice(field);
            }
        }
        Value::Empty => varint::put(out, 0),
    }
    Ok(())
}

/// Encodes parameters with delta-encoded types. Entries must be sorted by type.
pub fn encode_parameters(entries: &[Entry]) -> Result<Vec<u8>, crate::InvalidData> {
    let mut out = Vec::new();
    let mut previous_type = 0u64;
    for entry in entries {
        let delta = entry
            .kind
            .checked_sub(previous_type)
            .ok_or(crate::InvalidData)?;
        varint::put(&mut out, delta);
        encode_value(&mut out, &entry.value)?;
        previous_type = entry.kind;
    }
    Ok(out)
}

/// Validates a list of Range Filters against a peer's MAX_FILTER_RANGES.
///
/// Returns `InvalidData` for an unknown filter kind, a duplicate
/// (Type, SetID, PropertyType) combination, a property filter without an even
/// Property Type, or a Publisher Priority outside 0-255.
pub fn validate_range_filters(
    filters: &[(u64, RangeFilter)],
    limit: u64,
) -> Result<(), crate::InvalidData> {
    let mut count = 0u64;
    let mut seen = Vec::new();
    for (kind, filter) in filters {
        let is_property = matches!(*kind, OBJECT_PROPERTY_FILTER | TRACK_PROPERTY_FILTER);
        let is_other = matches!(*kind, SUBGROUP_FILTER | OBJECT_ID_FILTER | PRIORITY_FILTER);
        if !is_property && !is_other {
            return Err(crate::InvalidData);
        }
        if is_property != filter.property_type.is_some() {
            return Err(crate::InvalidData);
        }
        if *kind == PRIORITY_FILTER
            && filter.ranges.iter().any(|range| {
                range.start > u64::from(u8::MAX)
                    || range.end.is_some_and(|end| end > u64::from(u8::MAX))
            })
        {
            return Err(crate::InvalidData);
        }
        count += filter.ranges.len() as u64;
        let key = (*kind, filter.set_id, filter.property_type);
        if seen.contains(&key) {
            return Err(crate::InvalidData);
        }
        seen.push(key);
    }
    if count > limit {
        return Err(crate::InvalidData);
    }
    Ok(())
}

/// Encodes the body of FILL_PARAMETERS: a count followed by parameters.
pub fn encode_fill_parameters(entries: &[Entry]) -> Result<Vec<u8>, crate::InvalidData> {
    let mut out = Vec::new();
    varint::put(&mut out, entries.len() as u64);
    out.extend_from_slice(&encode_parameters(entries)?);
    Ok(out)
}

/// Decodes the body of FILL_PARAMETERS. Only the parameter types listed in
/// Section 9.20.15 may appear inside it.
pub fn parse_fill_parameters(input: &[u8]) -> DecodeResult<Vec<Entry>> {
    let (count, a) = varint::get(input)?;
    let (entries, used) = parse_parameters(&input[a..], count)?;
    if a + used != input.len() {
        return Err(DecodeError::Invalid);
    }
    let allowed = [
        FILL_TIMEOUT,
        SUBSCRIBER_PRIORITY,
        LOCATION_FILTER,
        GROUP_ORDER,
        SUBGROUP_FILTER,
        OBJECT_ID_FILTER,
        PRIORITY_FILTER,
        OBJECT_PROPERTY_FILTER,
    ];
    if entries.iter().any(|entry| !allowed.contains(&entry.kind)) {
        return Err(DecodeError::Invalid);
    }
    Ok(entries)
}

/// Encodes track or object properties. Even types carry a varint, odd types
/// carry length-prefixed bytes; types are delta-encoded.
pub fn encode_properties(entries: &[Entry]) -> Result<Vec<u8>, crate::InvalidData> {
    let mut out = Vec::new();
    let mut previous_type = 0u64;
    for entry in entries {
        let delta = entry
            .kind
            .checked_sub(previous_type)
            .ok_or(crate::InvalidData)?;
        varint::put(&mut out, delta);
        match (entry.kind % 2, &entry.value) {
            (0, Value::VarInt(value)) => varint::put(&mut out, *value),
            (1, Value::Bytes(bytes)) => {
                varint::put(&mut out, bytes.len() as u64);
                out.extend_from_slice(bytes);
            }
            _ => return Err(crate::InvalidData),
        }
        previous_type = entry.kind;
    }
    Ok(out)
}

/// Parses a property value. Unlike message parameters, track and object
/// properties use parity alone: even types carry a varint, odd types carry
/// length-prefixed bytes. LOC Timestamp (0x10) is a varint here, not the
/// message parameter FORWARD byte.
fn parse_property_value(input: &[u8], kind: u64) -> DecodeResult<(Value, usize)> {
    if kind.is_multiple_of(2) {
        let (value, len) = varint::get(input)?;
        Ok((Value::VarInt(value), len))
    } else {
        let (len, a) = varint::get(input)?;
        let len = crate::to_usize(len)?;
        if len > u16::MAX as usize {
            return Err(DecodeError::Invalid);
        }
        let bytes = crate::take(input, a, len)?;
        Ok((Value::Bytes(bytes.to_vec()), a + len))
    }
}

/// Parses a track or object property list, which runs to the end of the payload.
pub fn parse_properties(input: &[u8]) -> DecodeResult<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut previous_type = 0u64;
    while offset < input.len() {
        let (delta, a) = varint::get(&input[offset..])?;
        let kind = previous_type
            .checked_add(delta)
            .ok_or(DecodeError::Invalid)?;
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
                value: Value::Location {
                    group: 10,
                    object: 2
                }
            }
        );
        assert_eq!(entries[1].kind, FORWARD);
        assert_eq!(entries[1].value, Value::Uint8(1));
        assert_eq!(entries[2].kind, LOCATION_FILTER);
        assert_eq!(
            entries[2].value,
            Value::Filter {
                kind: 5,
                fields: Vec::new()
            }
        );
    }

    #[test]
    fn range_filter_roundtrip_and_matching() {
        let filter = RangeFilter::new(
            1,
            None,
            vec![
                Range {
                    start: 3,
                    end: Some(5),
                },
                Range {
                    start: 10,
                    end: Some(15),
                },
            ],
        )
        .unwrap();
        let body = filter.encode_body().unwrap();
        // SetID, then Start=3, End delta=2, Start delta=5, End delta=5.
        assert_eq!(body, [1, 3, 2, 5, 5]);
        let parsed = RangeFilter::parse_body(SUBGROUP_FILTER, &body).unwrap();
        assert_eq!(parsed, filter);
        assert!(filter.matches(3));
        assert!(filter.matches(15));
        assert!(!filter.matches(6));
    }

    #[test]
    fn range_filter_parameters_roundtrip() {
        let filter = RangeFilter::new(
            2,
            Some(0x40),
            vec![Range {
                start: 10,
                end: Some(20),
            }],
        )
        .unwrap();
        let entries = vec![
            Entry {
                kind: OBJECT_DELIVERY_TIMEOUT,
                value: Value::VarInt(500),
            },
            Entry {
                kind: OBJECT_PROPERTY_FILTER,
                value: Value::RangeFilter(filter.clone()),
            },
        ];
        let bytes = encode_parameters(&entries).unwrap();
        let (parsed, consumed) = parse_parameters(&bytes, 2).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(parsed, entries);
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
    #[test]
    fn fill_parameters_roundtrip() {
        let entries = vec![Entry {
            kind: LOCATION_FILTER,
            value: Value::Filter {
                kind: 1,
                fields: vec![1],
            },
        }];
        let bytes = encode_fill_parameters(&entries).unwrap();
        assert_eq!(bytes, [0x01, 0x21, 0x01, 0x01]);
        assert_eq!(parse_fill_parameters(&bytes).unwrap(), entries);
    }
    #[test]
    fn authorization_token_parameter_roundtrip() {
        let token = crate::auth::Token::register(2, 7, b"secret");
        let entries = vec![Entry {
            kind: AUTHORIZATION_TOKEN,
            value: Value::Bytes(token.encode().unwrap()),
        }];
        let bytes = encode_parameters(&entries).unwrap();
        let (parsed, consumed) = parse_parameters(&bytes, 1).unwrap();
        assert_eq!(consumed, bytes.len());
        let Value::Bytes(body) = &parsed[0].value else {
            panic!("AUTHORIZATION_TOKEN must be bytes");
        };
        assert_eq!(crate::auth::Token::parse(body).unwrap().0, token);
    }

    #[test]
    fn fill_parameters_reject_other_types() {
        let entries = vec![Entry {
            kind: FORWARD,
            value: Value::Uint8(1),
        }];
        let bytes = encode_fill_parameters(&entries).unwrap();
        assert_eq!(parse_fill_parameters(&bytes), Err(DecodeError::Invalid));
    }

    #[test]
    fn range_filter_limits_and_duplicates_are_checked() {
        let filter = RangeFilter::new(
            0,
            None,
            vec![Range {
                start: 1,
                end: Some(2),
            }],
        )
        .unwrap();
        assert!(validate_range_filters(&[(OBJECT_ID_FILTER, filter.clone())], 1).is_ok());
        assert!(validate_range_filters(&[(OBJECT_ID_FILTER, filter.clone())], 0).is_err());
        assert!(
            validate_range_filters(
                &[
                    (OBJECT_ID_FILTER, filter.clone()),
                    (OBJECT_ID_FILTER, filter.clone())
                ],
                2
            )
            .is_err()
        );

        let priority = RangeFilter::new(
            0,
            None,
            vec![Range {
                start: 0,
                end: Some(256),
            }],
        )
        .unwrap();
        assert!(validate_range_filters(&[(PRIORITY_FILTER, priority)], 1).is_err());

        let property = RangeFilter::new(
            0,
            None,
            vec![Range {
                start: 1,
                end: Some(2),
            }],
        )
        .unwrap();
        assert!(validate_range_filters(&[(OBJECT_PROPERTY_FILTER, property)], 1).is_err());
    }
}
