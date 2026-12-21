//! Control messages (draft-22): SETUP, SUBSCRIBE, PUBLISH and their responses.
//!
//! Every message is a varint Type, a 16-bit Length, then the payload.

use crate::{DecodeError, DecodeResult, NeedMore, varint};

pub const GOAWAY: u64 = 0x10;
pub const PUBLISH_NAMESPACE: u64 = 0x06;
pub const SETUP: u64 = 0x2F00;
pub const SUBSCRIBE: u64 = 0x03;
pub const SUBSCRIBE_OK: u64 = 0x04;
pub const REQUEST_ERROR: u64 = 0x05;
pub const REQUEST_OK: u64 = 0x07;
pub const PUBLISH: u64 = 0x1D;
pub const PUBLISH_DONE: u64 = 0x0B;
pub const PUBLISH_STATE_NOTIFY: u64 = 0x22;
pub const PUBLISH_SKIPPED: u64 = 0x0F;
pub const TRACK_STATUS: u64 = 0x0D;
pub const REQUEST_UPDATE: u64 = 0x02;
pub const FETCH: u64 = 0x16;
pub const FETCH_OK: u64 = 0x18;
pub const SUBSCRIBE_NAMESPACE: u64 = 0x50;
pub const SUBSCRIBE_TRACKS: u64 = 0x51;
pub const NAMESPACE: u64 = 0x08;
pub const NAMESPACE_DONE: u64 = 0x0E;

/// Wraps an already encoded payload in a control message header.
pub fn encode_message(kind: u64, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put_message(&mut out, kind, payload);
    out
}

/// True for every message type defined in draft-22 Table 5.
pub fn is_known_message(kind: u64) -> bool {
    matches!(
        kind,
        SETUP
            | GOAWAY
            | SUBSCRIBE
            | SUBSCRIBE_OK
            | REQUEST_ERROR
            | REQUEST_OK
            | PUBLISH
            | PUBLISH_DONE
            | PUBLISH_STATE_NOTIFY
            | PUBLISH_SKIPPED
            | TRACK_STATUS
            | REQUEST_UPDATE
            | FETCH
            | FETCH_OK
            | SUBSCRIBE_NAMESPACE
            | SUBSCRIBE_TRACKS
            | NAMESPACE
            | NAMESPACE_DONE
            | PUBLISH_NAMESPACE
    )
}

/// True for messages that MUST be the first message on a new bidi stream.
pub fn is_request_first(kind: u64) -> bool {
    matches!(
        kind,
        SUBSCRIBE
            | PUBLISH
            | FETCH
            | TRACK_STATUS
            | PUBLISH_NAMESPACE
            | SUBSCRIBE_NAMESPACE
            | SUBSCRIBE_TRACKS
    )
}

/// True for request messages, including REQUEST_UPDATE.
pub fn is_request(kind: u64) -> bool {
    is_request_first(kind) || kind == REQUEST_UPDATE
}

/// REQUEST_ERROR codes (draft-22 Section 16.11.2).
pub mod request_error_code {
    pub const INTERNAL_ERROR: u64 = 0x0;
    pub const UNAUTHORIZED: u64 = 0x1;
    pub const TIMEOUT: u64 = 0x2;
    pub const NOT_SUPPORTED: u64 = 0x3;
    pub const MALFORMED_AUTH_TOKEN: u64 = 0x4;
    pub const EXPIRED_AUTH_TOKEN: u64 = 0x5;
    pub const GOING_AWAY: u64 = 0x6;
    pub const EXCESSIVE_LOAD: u64 = 0x9;
    pub const DOES_NOT_EXIST: u64 = 0x10;
    pub const INVALID_RANGE: u64 = 0x11;
    pub const MALFORMED_TRACK: u64 = 0x12;
    pub const UNINTERESTED: u64 = 0x20;
    pub const PREFIX_OVERLAP: u64 = 0x30;
    pub const NAMESPACE_TOO_LARGE: u64 = 0x31;
    pub const UNSUPPORTED_EXTENSION: u64 = 0x33;
    pub const REDIRECT: u64 = 0x34;
    pub const CONFLICTING_FILTERS: u64 = 0x35;
    pub const INVALID_FILTER: u64 = 0x36;
}

// SETUP option types.
const OPTION_PATH: u64 = 0x01;
const OPTION_AUTH_TOKEN_CACHE: u64 = 0x04;
const OPTION_IMPLEMENTATION: u64 = 0x07;
const OPTION_AUTHORITY: u64 = 0x05;
const OPTION_MAX_FILTER_RANGES: u64 = 0x06;
const OPTION_MAX_REQUEST_UPDATES: u64 = 0x08;

/// A parsed control message header: type, payload, and total wire length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message<'a> {
    pub kind: u64,
    pub payload: &'a [u8],
    pub consumed: usize,
}

fn put_message(out: &mut Vec<u8>, kind: u64, payload: &[u8]) {
    varint::put(out, kind);
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(payload);
}

fn put_tuple_field(out: &mut Vec<u8>, field: &[u8]) {
    varint::put(out, field.len() as u64);
    out.extend_from_slice(field);
}

fn put_namespace(out: &mut Vec<u8>, fields: &[&[u8]]) {
    varint::put(out, fields.len() as u64);
    for field in fields {
        put_tuple_field(out, field);
    }
}

fn put_parameters(
    out: &mut Vec<u8>,
    parameters: &[crate::params::Entry],
) -> Result<(), crate::InvalidData> {
    let encoded = crate::params::encode_parameters(parameters)?;
    varint::put(out, parameters.len() as u64);
    out.extend_from_slice(&encoded);
    Ok(())
}

fn put_properties(
    out: &mut Vec<u8>,
    properties: &[crate::params::Entry],
) -> Result<(), crate::InvalidData> {
    out.extend_from_slice(&crate::params::encode_properties(properties)?);
    Ok(())
}

/// Appends one byte-string option. `type_delta` is relative to the previous type.
fn put_bytes_option(out: &mut Vec<u8>, type_delta: u64, value: &[u8]) {
    varint::put(out, type_delta);
    put_tuple_field(out, value);
}

/// Appends one varint option (even Setup Option types).
fn put_varint_option(out: &mut Vec<u8>, type_delta: u64, value: u64) {
    varint::put(out, type_delta);
    varint::put(out, value);
}

/// CLIENT_SETUP for raw QUIC, which carries PATH and AUTHORITY as options.
pub fn encode_setup(path: &[u8], authority: &[u8]) -> Vec<u8> {
    encode_setup_with_options(path, authority, 0, 0)
}

/// SETUP with the MAX_FILTER_RANGES and MAX_REQUEST_UPDATES options.
/// A zero value means "not advertised", which keeps the default.
pub fn encode_setup_with_options(
    path: &[u8],
    authority: &[u8],
    max_filter_ranges: u64,
    max_request_updates: u64,
) -> Vec<u8> {
    let mut payload = Vec::new();
    put_bytes_option(&mut payload, OPTION_PATH, path);
    let mut previous = OPTION_PATH;
    put_bytes_option(&mut payload, OPTION_AUTHORITY - previous, authority);
    previous = OPTION_AUTHORITY;
    if max_filter_ranges > 0 {
        put_varint_option(
            &mut payload,
            OPTION_MAX_FILTER_RANGES - previous,
            max_filter_ranges,
        );
        previous = OPTION_MAX_FILTER_RANGES;
    }
    if max_request_updates > 0 {
        put_varint_option(
            &mut payload,
            OPTION_MAX_REQUEST_UPDATES - previous,
            max_request_updates,
        );
    }

    let mut out = Vec::new();
    put_message(&mut out, SETUP, &payload);
    out
}

/// A draft-22 Location Filter. End Group fields are deltas from the start
/// group on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationFilter {
    None,
    RelativeStart {
        start_group: u64,
    },
    AbsoluteStart {
        group: u64,
        object: u64,
    },
    AbsoluteStartGroupEnd {
        start_group: u64,
        start_object: u64,
        end_group: u64,
    },
    AbsoluteRange {
        start_group: u64,
        start_object: u64,
        end_group: u64,
        end_object: u64,
    },
    NextObject,
}

#[cfg(test)]
fn put_location_filter(
    out: &mut Vec<u8>,
    filter: LocationFilter,
) -> Result<(), crate::InvalidData> {
    match filter {
        LocationFilter::None => varint::put(out, 0),
        LocationFilter::RelativeStart { start_group } => {
            varint::put(out, 1);
            varint::put(out, start_group);
        }
        LocationFilter::AbsoluteStart { group, object } => {
            varint::put(out, 2);
            varint::put(out, group);
            varint::put(out, object);
        }
        LocationFilter::AbsoluteStartGroupEnd {
            start_group,
            start_object,
            end_group,
        } => {
            let delta = end_group
                .checked_sub(start_group)
                .ok_or(crate::InvalidData)?;
            varint::put(out, 3);
            varint::put(out, start_group);
            varint::put(out, start_object);
            varint::put(out, delta);
        }
        LocationFilter::AbsoluteRange {
            start_group,
            start_object,
            end_group,
            end_object,
        } => {
            let delta = end_group
                .checked_sub(start_group)
                .ok_or(crate::InvalidData)?;
            varint::put(out, 4);
            varint::put(out, start_group);
            varint::put(out, start_object);
            varint::put(out, delta);
            varint::put(out, end_object);
        }
        LocationFilter::NextObject => varint::put(out, 5),
    }
    Ok(())
}

fn location_filter_value(
    filter: LocationFilter,
) -> Result<crate::params::Value, crate::InvalidData> {
    use crate::params::Value;
    Ok(match filter {
        LocationFilter::None => Value::Filter {
            kind: 0,
            fields: Vec::new(),
        },
        LocationFilter::RelativeStart { start_group } => Value::Filter {
            kind: 1,
            fields: vec![start_group],
        },
        LocationFilter::AbsoluteStart { group, object } => Value::Filter {
            kind: 2,
            fields: vec![group, object],
        },
        LocationFilter::AbsoluteStartGroupEnd {
            start_group,
            start_object,
            end_group,
        } => Value::Filter {
            kind: 3,
            fields: vec![
                start_group,
                start_object,
                end_group
                    .checked_sub(start_group)
                    .ok_or(crate::InvalidData)?,
            ],
        },
        LocationFilter::AbsoluteRange {
            start_group,
            start_object,
            end_group,
            end_object,
        } => Value::Filter {
            kind: 4,
            fields: vec![
                start_group,
                start_object,
                end_group
                    .checked_sub(start_group)
                    .ok_or(crate::InvalidData)?,
                end_object,
            ],
        },
        LocationFilter::NextObject => Value::Filter {
            kind: 5,
            fields: Vec::new(),
        },
    })
}

/// Rebuilds a Location Filter from a parsed parameter value.
pub fn location_filter_from_value(kind: u64, fields: &[u64]) -> Option<LocationFilter> {
    Some(match kind {
        0 if fields.is_empty() => LocationFilter::None,
        1 if fields.len() == 1 => LocationFilter::RelativeStart {
            start_group: fields[0],
        },
        2 if fields.len() == 2 => LocationFilter::AbsoluteStart {
            group: fields[0],
            object: fields[1],
        },
        3 if fields.len() == 3 => LocationFilter::AbsoluteStartGroupEnd {
            start_group: fields[0],
            start_object: fields[1],
            end_group: fields[0].checked_add(fields[2])?,
        },
        4 if fields.len() == 4 => LocationFilter::AbsoluteRange {
            start_group: fields[0],
            start_object: fields[1],
            end_group: fields[0].checked_add(fields[2])?,
            end_object: fields[3],
        },
        5 if fields.is_empty() => LocationFilter::NextObject,
        _ => return None,
    })
}

/// Rebuilds a Location Filter from a LOCATION_FILTER parameter entry.
pub fn location_filter_from_entry(entry: &crate::params::Entry) -> Option<LocationFilter> {
    if entry.kind != crate::params::LOCATION_FILTER {
        return None;
    }
    match &entry.value {
        crate::params::Value::Filter { kind, fields } => location_filter_from_value(*kind, fields),
        _ => None,
    }
}

/// Wraps a Location Filter as a LOCATION_FILTER parameter entry.
pub fn location_filter_entry(
    filter: LocationFilter,
) -> Result<crate::params::Entry, crate::InvalidData> {
    Ok(crate::params::Entry {
        kind: crate::params::LOCATION_FILTER,
        value: location_filter_value(filter)?,
    })
}

/// Decodes a Location Filter value, including its fields.
pub fn parse_location_filter(input: &[u8]) -> DecodeResult<(LocationFilter, usize)> {
    let (kind, a) = varint::get(input)?;
    let mut offset = a;
    let filter = match kind {
        0 => LocationFilter::None,
        1 => {
            let (start_group, n) = varint::get(&input[offset..])?;
            offset += n;
            LocationFilter::RelativeStart { start_group }
        }
        2 => {
            let (group, n) = varint::get(&input[offset..])?;
            offset += n;
            let (object, m) = varint::get(&input[offset..])?;
            offset += m;
            LocationFilter::AbsoluteStart { group, object }
        }
        3 => {
            let (start_group, n) = varint::get(&input[offset..])?;
            offset += n;
            let (start_object, m) = varint::get(&input[offset..])?;
            offset += m;
            let (end_delta, k) = varint::get(&input[offset..])?;
            offset += k;
            LocationFilter::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group: start_group
                    .checked_add(end_delta)
                    .ok_or(DecodeError::Invalid)?,
            }
        }
        4 => {
            let (start_group, n) = varint::get(&input[offset..])?;
            offset += n;
            let (start_object, m) = varint::get(&input[offset..])?;
            offset += m;
            let (end_delta, k) = varint::get(&input[offset..])?;
            offset += k;
            let (end_object, l) = varint::get(&input[offset..])?;
            offset += l;
            LocationFilter::AbsoluteRange {
                start_group,
                start_object,
                end_group: start_group
                    .checked_add(end_delta)
                    .ok_or(DecodeError::Invalid)?,
                end_object,
            }
        }
        5 => LocationFilter::NextObject,
        _ => return Err(DecodeError::Invalid),
    };
    Ok((filter, offset))
}

/// Server SETUP. A server does not send PATH or AUTHORITY, so the payload is
/// empty. Clients that do not need any server options can use this as-is.
pub fn encode_server_setup() -> Vec<u8> {
    let mut out = Vec::new();
    put_message(&mut out, SETUP, &[]);
    out
}

/// Server SETUP advertising MAX_AUTH_TOKEN_CACHE_SIZE (Option Type 0x04).
pub fn encode_server_setup_with_max_auth_token_cache(size: u64) -> Vec<u8> {
    encode_server_setup_with_limits(size, 0, 0)
}

/// Server SETUP advertising the auth-token, filter-range and request-update
/// limits. Zero values are omitted.
pub fn encode_server_setup_with_limits(
    max_auth_token_cache_size: u64,
    max_filter_ranges: u64,
    max_request_updates: u64,
) -> Vec<u8> {
    let mut payload = Vec::new();
    let mut previous = 0u64;
    if max_auth_token_cache_size > 0 {
        put_varint_option(
            &mut payload,
            OPTION_AUTH_TOKEN_CACHE - previous,
            max_auth_token_cache_size,
        );
        previous = OPTION_AUTH_TOKEN_CACHE;
    }
    if max_filter_ranges > 0 {
        put_varint_option(
            &mut payload,
            OPTION_MAX_FILTER_RANGES - previous,
            max_filter_ranges,
        );
        previous = OPTION_MAX_FILTER_RANGES;
    }
    put_bytes_option(
        &mut payload,
        OPTION_IMPLEMENTATION - previous,
        b"moqumoqu/0.1",
    );
    previous = OPTION_IMPLEMENTATION;
    if max_request_updates > 0 {
        put_varint_option(
            &mut payload,
            OPTION_MAX_REQUEST_UPDATES - previous,
            max_request_updates,
        );
    }
    let mut out = Vec::new();
    put_message(&mut out, SETUP, &payload);
    out
}

/// Decoded client SETUP options. Unknown options are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupOptions {
    pub path: Option<Vec<u8>>,
    pub authority: Option<Vec<u8>>,
    pub implementation: Option<Vec<u8>>,
    pub max_auth_token_cache_size: u64,
    pub max_filter_ranges: u64,
    pub max_request_updates: u64,
}

pub fn parse_setup_options(payload: &[u8]) -> DecodeResult<SetupOptions> {
    enum Value {
        VarInt(u64),
        Bytes(Vec<u8>),
    }
    let mut options = SetupOptions::default();
    let mut offset = 0;
    let mut previous = 0u64;
    while offset < payload.len() {
        let (delta, a) = varint::get(&payload[offset..])?;
        offset += a;
        let kind = previous.checked_add(delta).ok_or(DecodeError::Invalid)?;
        let value = if kind % 2 == 0 {
            let (value, n) = varint::get(&payload[offset..])?;
            offset += n;
            Value::VarInt(value)
        } else {
            let (len, n) = varint::get(&payload[offset..])?;
            offset += n;
            let len = crate::to_usize(len)?;
            if len > u16::MAX as usize {
                return Err(DecodeError::Invalid);
            }
            let value = crate::take(payload, offset, len)?.to_vec();
            offset += len;
            Value::Bytes(value)
        };
        match (kind, value) {
            (0x01, Value::Bytes(value)) => options.path = Some(value),
            (0x05, Value::Bytes(value)) => options.authority = Some(value),
            (0x07, Value::Bytes(value)) => options.implementation = Some(value),
            (0x04, Value::VarInt(value)) => {
                options.max_auth_token_cache_size = value;
            }
            (0x06, Value::VarInt(value)) => options.max_filter_ranges = value,
            (0x08, Value::VarInt(value)) => options.max_request_updates = value,
            _ => {}
        }
        previous = kind;
    }
    Ok(options)
}

/// SUBSCRIBE asking for objects published from now on (LOCATION_FILTER NextObject).
pub fn encode_subscribe(request_id: u64, namespace: &[&[u8]], track: &[u8]) -> Vec<u8> {
    encode_subscribe_with_filter(request_id, namespace, track, LocationFilter::NextObject)
        .expect("NextObject is always a valid filter")
}

/// SUBSCRIBE with an explicit Location Filter.
pub fn encode_subscribe_with_filter(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    filter: LocationFilter,
) -> Result<Vec<u8>, crate::InvalidData> {
    encode_subscribe_with_options(request_id, namespace, track, filter, &[], 0, 0)
}

/// SUBSCRIBE with Location Filter, Range Filters and delivery timeouts.
///
/// Parameters are sorted by type. A timeout of 0 means "no timeout", so the
/// parameter is omitted.
pub fn encode_subscribe_with_options(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    filter: LocationFilter,
    range_filters: &[(u64, crate::params::RangeFilter)],
    object_timeout_ms: u64,
    subgroup_timeout_ms: u64,
) -> Result<Vec<u8>, crate::InvalidData> {
    encode_subscribe_with_fill_options(
        request_id,
        namespace,
        track,
        filter,
        range_filters,
        object_timeout_ms,
        subgroup_timeout_ms,
        None,
    )
}

/// SUBSCRIBE that asks for a fill fetch stream with `fill_parameters`.
pub fn encode_subscribe_with_fill(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    filter: LocationFilter,
    fill_parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    encode_subscribe_with_fill_options(
        request_id,
        namespace,
        track,
        filter,
        &[],
        0,
        0,
        Some(fill_parameters),
    )
}

/// Builds the standard SUBSCRIBE parameter list, including an optional
/// FILL_PARAMETERS body. Callers may append more parameters (for example an
/// AUTHORIZATION_TOKEN) and use `encode_subscribe_with_parameters`.
pub fn subscribe_parameters(
    filter: LocationFilter,
    range_filters: &[(u64, crate::params::RangeFilter)],
    object_timeout_ms: u64,
    subgroup_timeout_ms: u64,
    fill_parameters: Option<&[crate::params::Entry]>,
) -> Result<Vec<crate::params::Entry>, crate::InvalidData> {
    use crate::params::{Entry, Value};

    let mut parameters = Vec::new();
    if object_timeout_ms > 0 {
        parameters.push(Entry {
            kind: crate::params::OBJECT_DELIVERY_TIMEOUT,
            value: Value::VarInt(object_timeout_ms),
        });
    }
    if subgroup_timeout_ms > 0 {
        parameters.push(Entry {
            kind: crate::params::SUBGROUP_DELIVERY_TIMEOUT,
            value: Value::VarInt(subgroup_timeout_ms),
        });
    }
    parameters.push(Entry {
        kind: crate::params::FORWARD,
        value: Value::Uint8(1),
    });
    parameters.push(Entry {
        kind: crate::params::SUBSCRIBER_PRIORITY,
        value: Value::Uint8(128),
    });
    parameters.push(Entry {
        kind: crate::params::LOCATION_FILTER,
        value: location_filter_value(filter)?,
    });
    parameters.push(Entry {
        kind: crate::params::GROUP_ORDER,
        value: Value::Uint8(1),
    });
    for (kind, filter) in range_filters {
        parameters.push(Entry {
            kind: *kind,
            value: Value::RangeFilter(filter.clone()),
        });
    }
    if let Some(fill) = fill_parameters {
        parameters.push(Entry {
            kind: crate::params::FILL_PARAMETERS,
            value: Value::Bytes(crate::params::encode_fill_parameters(fill)?),
        });
    }
    parameters.push(Entry {
        kind: crate::params::INCLUDE_PROPERTIES,
        value: Value::Uint8(1),
    });
    parameters.sort_by_key(|entry| entry.kind);
    Ok(parameters)
}

/// SUBSCRIBE with an explicit parameter list, sorted by type.
pub fn encode_subscribe_with_parameters(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_tuple_field(&mut payload, track);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, SUBSCRIBE, &payload);
    Ok(out)
}

/// The full SUBSCRIBE encoder: options plus an optional FILL_PARAMETERS body.
#[allow(clippy::too_many_arguments)]
pub fn encode_subscribe_with_fill_options(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    filter: LocationFilter,
    range_filters: &[(u64, crate::params::RangeFilter)],
    object_timeout_ms: u64,
    subgroup_timeout_ms: u64,
    fill_parameters: Option<&[crate::params::Entry]>,
) -> Result<Vec<u8>, crate::InvalidData> {
    let parameters = subscribe_parameters(
        filter,
        range_filters,
        object_timeout_ms,
        subgroup_timeout_ms,
        fill_parameters,
    )?;
    encode_subscribe_with_parameters(request_id, namespace, track, &parameters)
}

/// SUBSCRIBE with a RENDEZVOUS_TIMEOUT parameter (milliseconds).
///
/// Parameters stay sorted by type: RENDEZVOUS_TIMEOUT (0x04) comes first.
pub fn encode_subscribe_with_rendezvous_timeout(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    timeout_ms: u64,
) -> Vec<u8> {
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_tuple_field(&mut payload, track);
    varint::put(&mut payload, 6);
    varint::put(&mut payload, 0x04);
    varint::put(&mut payload, timeout_ms);
    varint::put(&mut payload, 0x0C); // FORWARD - RENDEZVOUS_TIMEOUT
    payload.push(1);
    varint::put(&mut payload, 0x10); // SUBSCRIBER_PRIORITY - FORWARD
    payload.push(128);
    varint::put(&mut payload, 0x01); // LOCATION_FILTER - SUBSCRIBER_PRIORITY
    payload.push(5);
    varint::put(&mut payload, 0x01); // GROUP_ORDER - LOCATION_FILTER
    payload.push(1);
    varint::put(&mut payload, 0x13); // INCLUDE_PROPERTIES - GROUP_ORDER
    payload.push(1);

    let mut out = Vec::new();
    put_message(&mut out, SUBSCRIBE, &payload);
    out
}

/// PUBLISH_NAMESPACE: the publisher asks the relay to advertise a namespace.
pub fn encode_publish_namespace(request_id: u64, namespace: &[&[u8]]) -> Vec<u8> {
    encode_publish_namespace_with_parameters(request_id, namespace, &[])
        .expect("an empty parameter list is valid")
}

/// PUBLISH_NAMESPACE with an explicit parameter list, sorted by type.
pub fn encode_publish_namespace_with_parameters(
    request_id: u64,
    namespace: &[&[u8]],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, PUBLISH_NAMESPACE, &payload);
    Ok(out)
}

/// SUBSCRIBE_OK with a track alias, no parameters, and no properties.
pub fn encode_subscribe_ok(track_alias: u64) -> Vec<u8> {
    encode_subscribe_ok_with_largest(track_alias, None)
}

/// SUBSCRIBE_OK with an optional LARGEST_OBJECT (type 0x09) parameter.
pub fn encode_subscribe_ok_with_largest(track_alias: u64, largest: Option<(u64, u64)>) -> Vec<u8> {
    encode_subscribe_ok_with_largest_and_properties(track_alias, largest, &[])
}

/// SUBSCRIBE_OK with LARGEST_OBJECT and track properties.
pub fn encode_subscribe_ok_with_largest_and_properties(
    track_alias: u64,
    largest: Option<(u64, u64)>,
    properties: &[crate::params::Entry],
) -> Vec<u8> {
    let mut payload = Vec::new();
    varint::put(&mut payload, track_alias);
    match largest {
        Some((group, object)) => {
            varint::put(&mut payload, 1);
            varint::put(&mut payload, 0x09);
            varint::put(&mut payload, group);
            varint::put(&mut payload, object);
        }
        None => varint::put(&mut payload, 0),
    }
    crate::params::encode_properties(properties)
        .map(|encoded| payload.extend_from_slice(&encoded))
        .expect("track properties are valid");
    let mut out = Vec::new();
    put_message(&mut out, SUBSCRIBE_OK, &payload);
    out
}

/// REQUEST_OK, used as the response to PUBLISH_NAMESPACE and PUBLISH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestOk {
    pub parameters: Vec<crate::params::Entry>,
    pub properties: Vec<crate::params::Entry>,
}

pub fn parse_request_ok(payload: &[u8]) -> DecodeResult<RequestOk> {
    let (param_count, a) = varint::get(payload)?;
    let (parameters, used) = crate::params::parse_parameters(&payload[a..], param_count)?;
    let properties = crate::params::parse_properties(&payload[a + used..])?;
    Ok(RequestOk {
        parameters,
        properties,
    })
}

/// REQUEST_OK with no parameters and no track properties.
pub fn encode_request_ok() -> Vec<u8> {
    encode_request_ok_largest(None)
}

/// REQUEST_OK with an optional LARGEST_OBJECT (type 0x09) parameter.
pub fn encode_request_ok_largest(largest: Option<(u64, u64)>) -> Vec<u8> {
    encode_request_ok_largest_and_properties(largest, &[])
}

/// REQUEST_OK with LARGEST_OBJECT and track properties.
pub fn encode_request_ok_largest_and_properties(
    largest: Option<(u64, u64)>,
    properties: &[crate::params::Entry],
) -> Vec<u8> {
    let mut payload = Vec::new();
    match largest {
        Some((group, object)) => {
            varint::put(&mut payload, 1);
            varint::put(&mut payload, 0x09);
            varint::put(&mut payload, group);
            varint::put(&mut payload, object);
        }
        None => varint::put(&mut payload, 0),
    }
    crate::params::encode_properties(properties)
        .map(|encoded| payload.extend_from_slice(&encoded))
        .expect("track properties are valid");
    let mut out = Vec::new();
    put_message(&mut out, REQUEST_OK, &payload);
    out
}

/// PUBLISH asking to forward the track, with no track properties.
pub fn encode_publish(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    track_alias: u64,
) -> Vec<u8> {
    encode_publish_with_properties(request_id, namespace, track, track_alias, &[])
        .expect("FORWARD is always a valid parameter")
}

/// PUBLISH with extra track properties, such as delivery timeouts.
pub fn encode_publish_with_properties(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    track_alias: u64,
    properties: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let parameters = [crate::params::Entry {
        kind: crate::params::FORWARD,
        value: crate::params::Value::Uint8(1),
    }];
    encode_publish_with_parameters(
        request_id,
        namespace,
        track,
        track_alias,
        &parameters,
        properties,
    )
}

/// PUBLISH with explicit message parameters (for example FORWARD and an
/// AUTHORIZATION_TOKEN), sorted by type, plus track properties.
pub fn encode_publish_with_parameters(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    track_alias: u64,
    parameters: &[crate::params::Entry],
    properties: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_tuple_field(&mut payload, track);
    varint::put(&mut payload, track_alias);
    put_parameters(&mut payload, &sorted)?;
    put_properties(&mut payload, properties)?;

    let mut out = Vec::new();
    put_message(&mut out, PUBLISH, &payload);
    Ok(out)
}

/// Parses one control message header from the start of `input`.
pub fn parse_message(input: &[u8]) -> DecodeResult<Message<'_>> {
    let (kind, kind_len) = varint::get(input)?;
    if input.len() < kind_len + 2 {
        return Err(DecodeError::NeedMore);
    }
    let length = u16::from_be_bytes([input[kind_len], input[kind_len + 1]]) as usize;
    let start = kind_len + 2;
    if input.len() < start + length {
        return Err(DecodeError::NeedMore);
    }
    Ok(Message {
        kind,
        payload: &input[start..start + length],
        consumed: start + length,
    })
}

/// SUBSCRIBE_OK: track alias, parameters, then track properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscribeOk {
    pub track_alias: u64,
    pub parameters: Vec<crate::params::Entry>,
    pub properties: Vec<crate::params::Entry>,
}

/// Reads only the Track Alias, for callers that do not need the rest.
pub fn parse_subscribe_ok(payload: &[u8]) -> DecodeResult<u64> {
    let (track_alias, _) = varint::get(payload)?;
    Ok(track_alias)
}

/// Decodes the full SUBSCRIBE_OK body.
pub fn parse_subscribe_ok_full(payload: &[u8]) -> DecodeResult<SubscribeOk> {
    let (track_alias, a) = varint::get(payload)?;
    let (param_count, b) = varint::get(&payload[a..])?;
    let (parameters, used) = crate::params::parse_parameters(&payload[a + b..], param_count)?;
    let properties = crate::params::parse_properties(&payload[a + b + used..])?;
    Ok(SubscribeOk {
        track_alias,
        parameters,
        properties,
    })
}

/// GOAWAY: an optional new session URI and the sender's drain timeout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoAway {
    pub new_session_uri: Option<String>,
    pub timeout: u64,
}

/// GOAWAY: optional new session URI (length-prefixed) and drain timeout in ms.
pub fn encode_goaway(new_session_uri: Option<&[u8]>, timeout: u64) -> Vec<u8> {
    let mut payload = Vec::new();
    match new_session_uri {
        Some(uri) => {
            varint::put(&mut payload, uri.len() as u64);
            payload.extend_from_slice(uri);
        }
        None => varint::put(&mut payload, 0),
    }
    varint::put(&mut payload, timeout);

    let mut out = Vec::new();
    put_message(&mut out, GOAWAY, &payload);
    out
}

pub fn parse_goaway(payload: &[u8]) -> DecodeResult<GoAway> {
    let (uri_len, a) = varint::get(payload)?;
    let uri_len = crate::to_usize(uri_len)?;
    if uri_len > 8_192 {
        return Err(DecodeError::Invalid);
    }
    let uri = crate::take(payload, a, uri_len)?;
    let new_session_uri = if uri_len == 0 {
        None
    } else {
        Some(String::from_utf8_lossy(uri).into_owned())
    };
    let (timeout, b) = varint::get(&payload[a + uri_len..])?;
    if a + uri_len + b != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(GoAway {
        new_session_uri,
        timeout,
    })
}

/// REQUEST_ERROR fields, for logging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestError {
    pub code: u64,
    pub retry_interval: u64,
    pub reason: String,
}

/// REQUEST_ERROR: status code, retry interval in milliseconds, reason phrase.
pub fn encode_request_error(code: u64, retry_interval: u64, reason: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    varint::put(&mut payload, code);
    varint::put(&mut payload, retry_interval);
    varint::put(&mut payload, reason.len() as u64);
    payload.extend_from_slice(reason);

    let mut out = Vec::new();
    put_message(&mut out, REQUEST_ERROR, &payload);
    out
}

pub fn parse_request_error(payload: &[u8]) -> DecodeResult<RequestError> {
    let (code, a) = varint::get(payload)?;
    let (retry_interval, b) = varint::get(&payload[a..])?;
    let (reason_len, c) = varint::get(&payload[a + b..])?;
    let start = a + b + c;
    let reason_len = crate::to_usize(reason_len)?;
    let reason = crate::take(payload, start, reason_len)?;
    if start + reason_len != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(RequestError {
        code,
        retry_interval,
        reason: String::from_utf8_lossy(reason).into_owned(),
    })
}

/// PUBLISH_DONE status codes (draft-22).
pub mod publish_done_status {
    pub const INTERNAL_ERROR: u64 = 0x0;
    pub const UNAUTHORIZED: u64 = 0x1;
    pub const TRACK_ENDED: u64 = 0x2;
    pub const GOING_AWAY: u64 = 0x4;
    pub const TOO_FAR_BEHIND: u64 = 0x5;
    pub const EXPIRED: u64 = 0x6;
    pub const UPDATE_FAILED: u64 = 0x8;
    pub const EXCESSIVE_LOAD: u64 = 0x9;
    pub const MALFORMED_TRACK: u64 = 0x12;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishDone {
    pub status_code: u64,
    pub stream_count: u64,
    pub reason: String,
}

/// PUBLISH_DONE: the publisher has ended the track.
pub fn encode_publish_done(status_code: u64, stream_count: u64, reason: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    varint::put(&mut payload, status_code);
    varint::put(&mut payload, stream_count);
    varint::put(&mut payload, reason.len() as u64);
    payload.extend_from_slice(reason);

    let mut out = Vec::new();
    put_message(&mut out, PUBLISH_DONE, &payload);
    out
}

pub fn parse_publish_done(payload: &[u8]) -> DecodeResult<PublishDone> {
    let (status_code, a) = varint::get(payload)?;
    let (stream_count, b) = varint::get(&payload[a..])?;
    let (len, c) = varint::get(&payload[a + b..])?;
    let start = a + b + c;
    let len = crate::to_usize(len)?;
    let reason = crate::take(payload, start, len)?;
    if start + len != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(PublishDone {
        status_code,
        stream_count,
        reason: String::from_utf8_lossy(reason).into_owned(),
    })
}

/// PUBLISH_STATE_NOTIFY: an informative publisher-to-subscriber update.
pub fn encode_publish_state_notify(
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, PUBLISH_STATE_NOTIFY, &payload);
    Ok(out)
}

pub fn parse_publish_state_notify(payload: &[u8]) -> DecodeResult<Vec<crate::params::Entry>> {
    let (count, a) = varint::get(payload)?;
    let (parameters, used) = crate::params::parse_parameters(&payload[a..], count)?;
    if a + used != payload.len() {
        return Err(DecodeError::Invalid);
    }
    if parameters.iter().any(|entry| {
        !matches!(
            entry.kind,
            crate::params::LARGEST_OBJECT | crate::params::FORWARD | crate::params::LOCATION_FILTER
        )
    }) {
        return Err(DecodeError::Invalid);
    }
    Ok(parameters)
}

/// PUBLISH_SKIPPED: the publisher will not publish this track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishSkipped {
    pub namespace_suffix: Vec<Vec<u8>>,
    pub track: Vec<u8>,
}

pub fn encode_publish_skipped(namespace_suffix: &[&[u8]], track: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    put_namespace(&mut payload, namespace_suffix);
    put_tuple_field(&mut payload, track);

    let mut out = Vec::new();
    put_message(&mut out, PUBLISH_SKIPPED, &payload);
    out
}

pub fn parse_publish_skipped(payload: &[u8]) -> DecodeResult<PublishSkipped> {
    let (fields, a) = varint::get(payload)?;
    let mut offset = a;
    let mut namespace_suffix = Vec::new();
    for _ in 0..fields {
        let (len, n) = varint::get(&payload[offset..])?;
        offset += n;
        let len = crate::to_usize(len)?;
        let field = crate::take(payload, offset, len)?;
        namespace_suffix.push(field.to_vec());
        offset += len;
    }
    let (len, n) = varint::get(&payload[offset..])?;
    offset += n;
    let len = crate::to_usize(len)?;
    let track = crate::take(payload, offset, len)?;
    if offset + len != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(PublishSkipped {
        namespace_suffix,
        track: track.to_vec(),
    })
}

/// SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS share this body: request ID, a
/// namespace prefix, and parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceRequest {
    pub request_id: u64,
    pub namespace: Vec<Vec<u8>>,
    pub parameters: Vec<crate::params::Entry>,
}

pub fn parse_namespace_request(payload: &[u8]) -> DecodeResult<NamespaceRequest> {
    let (request_id, a) = varint::get(payload)?;
    let mut offset = a;
    let namespace = parse_namespace_fields(payload, &mut offset)?;
    let (param_count, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (parameters, used) = crate::params::parse_parameters(&payload[offset..], param_count)?;
    if offset + used != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(NamespaceRequest {
        request_id,
        namespace,
        parameters,
    })
}

/// PUBLISH_NAMESPACE: request ID, namespace prefix, and parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishNamespace {
    pub request_id: u64,
    pub namespace: Vec<Vec<u8>>,
    pub parameters: Vec<crate::params::Entry>,
}

pub fn parse_publish_namespace(payload: &[u8]) -> DecodeResult<PublishNamespace> {
    let (request_id, a) = varint::get(payload)?;
    let mut offset = a;
    let namespace = parse_namespace_fields(payload, &mut offset)?;
    let (param_count, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (parameters, used) = crate::params::parse_parameters(&payload[offset..], param_count)?;
    if offset + used != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(PublishNamespace {
        request_id,
        namespace,
        parameters,
    })
}

/// PUBLISH: request ID, track name, publisher alias, parameters and properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publish {
    pub request_id: u64,
    pub namespace: Vec<Vec<u8>>,
    pub track: Vec<u8>,
    pub track_alias: u64,
    pub parameters: Vec<crate::params::Entry>,
    pub properties: Vec<crate::params::Entry>,
}

pub fn parse_publish(payload: &[u8]) -> DecodeResult<Publish> {
    let (request_id, a) = varint::get(payload)?;
    let mut offset = a;
    let namespace = parse_namespace_fields(payload, &mut offset)?;
    let (track_len, n) = varint::get(&payload[offset..])?;
    offset += n;
    let track_len = crate::to_usize(track_len)?;
    let track = crate::take(payload, offset, track_len)?.to_vec();
    offset += track_len;
    let (track_alias, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (param_count, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (parameters, used) = crate::params::parse_parameters(&payload[offset..], param_count)?;
    offset += used;
    let properties = crate::params::parse_properties(&payload[offset..])?;
    Ok(Publish {
        request_id,
        namespace,
        track,
        track_alias,
        parameters,
        properties,
    })
}

fn parse_namespace_fields(payload: &[u8], offset: &mut usize) -> DecodeResult<Vec<Vec<u8>>> {
    let (fields, n) = varint::get(&payload[*offset..])?;
    *offset += n;
    let mut namespace = Vec::new();
    for _ in 0..fields {
        let (len, n) = varint::get(&payload[*offset..])?;
        *offset += n;
        let len = crate::to_usize(len)?;
        let field = crate::take(payload, *offset, len)?;
        namespace.push(field.to_vec());
        *offset += len;
    }
    Ok(namespace)
}

/// TRACK_STATUS has the same body as SUBSCRIBE. This encoder sends no
/// parameters, which asks for the track's status without delivery options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackStatus {
    pub request_id: u64,
    pub namespace: Vec<Vec<u8>>,
    pub track: Vec<u8>,
    pub parameters: Vec<crate::params::Entry>,
}

pub fn encode_track_status(request_id: u64, namespace: &[&[u8]], track: &[u8]) -> Vec<u8> {
    encode_track_status_with_parameters(request_id, namespace, track, &[])
        .expect("an empty parameter list is valid")
}

/// TRACK_STATUS with an explicit parameter list, sorted by type.
pub fn encode_track_status_with_parameters(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_tuple_field(&mut payload, track);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, TRACK_STATUS, &payload);
    Ok(out)
}

pub fn parse_track_status(payload: &[u8]) -> DecodeResult<TrackStatus> {
    let (request_id, a) = varint::get(payload)?;
    let (fields, b) = varint::get(&payload[a..])?;
    let mut offset = a + b;
    let mut namespace = Vec::new();
    for _ in 0..fields {
        let (len, n) = varint::get(&payload[offset..])?;
        offset += n;
        let len = crate::to_usize(len)?;
        let field = crate::take(payload, offset, len)?;
        namespace.push(field.to_vec());
        offset += len;
    }

    let (len, n) = varint::get(&payload[offset..])?;
    offset += n;
    let len = crate::to_usize(len)?;
    let track = crate::take(payload, offset, len)?.to_vec();
    offset += len;

    let (param_count, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (parameters, used) = crate::params::parse_parameters(&payload[offset..], param_count)?;
    if offset + used != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(TrackStatus {
        request_id,
        namespace,
        track,
        parameters,
    })
}

/// REQUEST_UPDATE, including SUBSCRIBE_UPDATE. Parameters are delta-encoded;
/// the helpers below send one parameter at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestUpdate {
    pub request_id: u64,
    pub parameters: Vec<crate::params::Entry>,
}

pub fn encode_request_update_priority(request_id: u64, priority: u8) -> Vec<u8> {
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    varint::put(&mut payload, 1); // one parameter
    varint::put(&mut payload, 0x20); // SUBSCRIBER_PRIORITY
    payload.push(priority);

    let mut out = Vec::new();
    put_message(&mut out, REQUEST_UPDATE, &payload);
    out
}

pub fn encode_request_update_forward(request_id: u64, forward: bool) -> Vec<u8> {
    encode_request_update_with_parameters(
        request_id,
        &[crate::params::Entry {
            kind: crate::params::FORWARD,
            value: crate::params::Value::Uint8(u8::from(forward)),
        }],
    )
    .expect("FORWARD is always a valid parameter")
}

/// REQUEST_UPDATE with an explicit parameter list, sorted by type.
pub fn encode_request_update_with_parameters(
    request_id: u64,
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, REQUEST_UPDATE, &payload);
    Ok(out)
}

pub fn parse_request_update(payload: &[u8]) -> DecodeResult<RequestUpdate> {
    let (request_id, a) = varint::get(payload)?;
    let (param_count, b) = varint::get(&payload[a..])?;
    let (parameters, used) = crate::params::parse_parameters(&payload[a + b..], param_count)?;
    if a + b + used != payload.len() {
        return Err(DecodeError::Invalid);
    }
    Ok(RequestUpdate {
        request_id,
        parameters,
    })
}

/// FETCH with an explicit parameter list. Parameters are sorted by type.
pub fn encode_fetch_with_parameters(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, namespace);
    put_tuple_field(&mut payload, track);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, FETCH, &payload);
    Ok(out)
}

/// FETCH a whole group with an AbsoluteStartGroupEnd filter (type 3).
pub fn encode_fetch_group(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    group: u64,
) -> Result<Vec<u8>, crate::InvalidData> {
    let parameters = [crate::params::Entry {
        kind: crate::params::LOCATION_FILTER,
        value: location_filter_value(LocationFilter::AbsoluteStartGroupEnd {
            start_group: group,
            start_object: 0,
            end_group: group,
        })?,
    }];
    encode_fetch_with_parameters(request_id, namespace, track, &parameters)
}

/// FETCH an inclusive absolute range with an AbsoluteRange filter (type 4).
pub fn encode_fetch_range(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    start_group: u64,
    start_object: u64,
    end_group: u64,
    end_object: u64,
) -> Result<Vec<u8>, crate::InvalidData> {
    let parameters = [crate::params::Entry {
        kind: crate::params::LOCATION_FILTER,
        value: location_filter_value(LocationFilter::AbsoluteRange {
            start_group,
            start_object,
            end_group,
            end_object,
        })?,
    }];
    encode_fetch_with_parameters(request_id, namespace, track, &parameters)
}

/// FETCH has the same body as TRACK_STATUS.
pub type FetchRequest = TrackStatus;

pub fn parse_fetch(payload: &[u8]) -> DecodeResult<FetchRequest> {
    parse_track_status(payload)
}

/// FETCH_OK: end-of-track flag, the last covered Location, parameters and
/// track properties.
pub fn encode_fetch_ok(
    end_of_track: bool,
    end_group: u64,
    end_object: u64,
    parameters: &[crate::params::Entry],
    properties: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    payload.push(u8::from(end_of_track));
    varint::put(&mut payload, end_group);
    varint::put(&mut payload, end_object);
    put_parameters(&mut payload, &sorted)?;
    put_properties(&mut payload, properties)?;

    let mut out = Vec::new();
    put_message(&mut out, FETCH_OK, &payload);
    Ok(out)
}

/// FETCH_OK with no parameters and no track properties.
pub fn encode_fetch_ok_simple(end_group: u64, end_object: u64) -> Vec<u8> {
    encode_fetch_ok(false, end_group, end_object, &[], &[])
        .expect("an empty parameter list is valid")
}

/// FETCH_OK: end-of-track flag, the last covered Location, then parameters and
/// track properties. Track properties are left unparsed for now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchOk {
    pub end_of_track: bool,
    pub end_group: u64,
    pub end_object: u64,
    pub parameters: Vec<crate::params::Entry>,
    pub properties: Vec<crate::params::Entry>,
}

pub fn parse_fetch_ok(payload: &[u8]) -> DecodeResult<FetchOk> {
    let end_of_track = *payload.first().ok_or(NeedMore)?;
    if end_of_track > 1 {
        return Err(DecodeError::Invalid);
    }
    let (end_group, a) = varint::get(&payload[1..])?;
    let (end_object, b) = varint::get(&payload[1 + a..])?;
    let mut offset = 1 + a + b;
    let (param_count, n) = varint::get(&payload[offset..])?;
    offset += n;
    let (parameters, used) = crate::params::parse_parameters(&payload[offset..], param_count)?;
    let properties = crate::params::parse_properties(&payload[offset + used..])?;
    Ok(FetchOk {
        end_of_track: end_of_track == 1,
        end_group,
        end_object,
        parameters,
        properties,
    })
}

/// SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS share a body: request ID, a
/// namespace prefix, and parameters.
pub fn encode_subscribe_namespace(request_id: u64, prefix: &[&[u8]]) -> Vec<u8> {
    encode_subscribe_namespace_with_parameters(request_id, prefix, &[])
        .expect("an empty parameter list is valid")
}

/// SUBSCRIBE_NAMESPACE with an explicit parameter list, sorted by type.
pub fn encode_subscribe_namespace_with_parameters(
    request_id: u64,
    prefix: &[&[u8]],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);
    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, prefix);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, SUBSCRIBE_NAMESPACE, &payload);
    Ok(out)
}

pub fn encode_subscribe_tracks(request_id: u64, prefix: &[&[u8]]) -> Vec<u8> {
    encode_subscribe_tracks_with_parameters(request_id, prefix, &[])
        .expect("an empty parameter list is valid")
}

/// SUBSCRIBE_TRACKS with Range Filters (for example TRACK_PROPERTY_FILTER).
pub fn encode_subscribe_tracks_with_parameters(
    request_id: u64,
    prefix: &[&[u8]],
    parameters: &[crate::params::Entry],
) -> Result<Vec<u8>, crate::InvalidData> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by_key(|entry| entry.kind);

    let mut payload = Vec::new();
    varint::put(&mut payload, request_id);
    put_namespace(&mut payload, prefix);
    put_parameters(&mut payload, &sorted)?;

    let mut out = Vec::new();
    put_message(&mut out, SUBSCRIBE_TRACKS, &payload);
    Ok(out)
}

/// NAMESPACE carries only the suffix below the SUBSCRIBE_NAMESPACE prefix.
pub fn encode_namespace(suffix: &[&[u8]]) -> Vec<u8> {
    let mut payload = Vec::new();
    put_namespace(&mut payload, suffix);
    let mut out = Vec::new();
    put_message(&mut out, NAMESPACE, &payload);
    out
}

/// NAMESPACE_DONE carries only the suffix below the prefix.
pub fn encode_namespace_done(suffix: &[&[u8]]) -> Vec<u8> {
    let mut payload = Vec::new();
    put_namespace(&mut payload, suffix);
    let mut out = Vec::new();
    put_message(&mut out, NAMESPACE_DONE, &payload);
    out
}

/// NAMESPACE carries the suffix below the subscribed prefix, and optionally a
/// parameter block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    pub suffix: Vec<Vec<u8>>,
    pub parameters: Vec<crate::params::Entry>,
}

pub fn parse_namespace(payload: &[u8]) -> DecodeResult<Namespace> {
    let (fields, a) = varint::get(payload)?;
    let mut offset = a;
    let mut suffix = Vec::new();
    for _ in 0..fields {
        let (len, n) = varint::get(&payload[offset..])?;
        offset += n;
        let len = crate::to_usize(len)?;
        let field = crate::take(payload, offset, len)?;
        suffix.push(field.to_vec());
        offset += len;
    }

    let parameters = if offset < payload.len() {
        let (count, n) = varint::get(&payload[offset..])?;
        offset += n;
        let (parameters, used) = crate::params::parse_parameters(&payload[offset..], count)?;
        if offset + used != payload.len() {
            return Err(DecodeError::Invalid);
        }
        parameters
    } else {
        Vec::new()
    };
    Ok(Namespace { suffix, parameters })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_roundtrip() {
        let bytes = encode_setup(b"/", b"192.0.2.1:14434");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SETUP);
        assert_eq!(message.consumed, bytes.len());

        let mut options = message.payload;
        let (kind, n) = varint::get(options).unwrap();
        assert_eq!(kind, OPTION_PATH);
        let (len, m) = varint::get(&options[n..]).unwrap();
        assert_eq!(&options[n + m..n + m + len as usize], b"/");
        options = &options[n + m + len as usize..];

        let (kind, n) = varint::get(options).unwrap();
        assert_eq!(kind, OPTION_AUTHORITY - OPTION_PATH);
        let (len, m) = varint::get(&options[n..]).unwrap();
        assert_eq!(&options[n + m..n + m + len as usize], b"192.0.2.1:14434");
    }

    #[test]
    fn setup_golden_bytes() {
        let bytes = encode_setup(b"/", b"host:1");
        assert_eq!(
            bytes,
            [
                0xAF, 0x00, // message type 0x2F00
                0x00, 0x0B, // payload length 11
                0x01, 0x01, b'/', // PATH
                0x04, 0x06, b'h', b'o', b's', b't', b':', b'1', // AUTHORITY
            ]
        );
    }

    #[test]
    fn subscribe_golden_bytes() {
        let bytes = encode_subscribe(0, &[b"moqumoqu"], b"text");
        assert_eq!(
            bytes,
            [
                0x03, // message type
                0x00, 0x1b, // payload length 27
                0x00, // request id
                0x01, 0x08, b'm', b'o', b'q', b'u', b'm', b'o', b'q', b'u', // namespace
                0x04, b't', b'e', b'x', b't', // track name
                0x05, // five parameters
                0x10, 0x01, // FORWARD
                0x10, 0x80, // SUBSCRIBER_PRIORITY
                0x01, 0x05, // LOCATION_FILTER NextObject
                0x01, 0x01, // GROUP_ORDER Ascending
                0x13, 0x01, // INCLUDE_PROPERTIES
            ]
        );
    }

    #[test]
    fn subscribe_with_rendezvous_timeout() {
        let bytes = encode_subscribe_with_rendezvous_timeout(
            0,
            &[b"nonexistent", b"rendezvous"],
            b"test-track",
            500,
        );
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE);
        let payload = message.payload;
        let (_, a) = varint::get(payload).unwrap();
        let (field_count, b) = varint::get(&payload[a..]).unwrap();
        assert_eq!(field_count, 2);
        let mut offset = a + b;
        for _ in 0..field_count {
            let (len, n) = varint::get(&payload[offset..]).unwrap();
            offset += n + len as usize;
        }
        let (track_len, n) = varint::get(&payload[offset..]).unwrap();
        offset += n + track_len as usize;
        let (param_count, n) = varint::get(&payload[offset..]).unwrap();
        assert_eq!(param_count, 6);
        offset += n;
        let (kind, n) = varint::get(&payload[offset..]).unwrap();
        assert_eq!(kind, 0x04);
        let (timeout, _) = varint::get(&payload[offset + n..]).unwrap();
        assert_eq!(timeout, 500);
    }

    #[test]
    fn publish_namespace_and_request_ok() {
        let bytes = encode_publish_namespace(3, &[b"moq-test", b"interop"]);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH_NAMESPACE);

        let payload = message.payload;
        let (request_id, a) = varint::get(payload).unwrap();
        assert_eq!(request_id, 3);
        let (fields, b) = varint::get(&payload[a..]).unwrap();
        assert_eq!(fields, 2);
        let mut offset = a + b;
        let names: [&[u8]; 2] = [b"moq-test", b"interop"];
        for expected in names {
            let (len, n) = varint::get(&payload[offset..]).unwrap();
            offset += n;
            assert_eq!(&payload[offset..offset + len as usize], expected);
            offset += len as usize;
        }
        assert_eq!(payload[offset], 0);

        let ok = parse_request_ok(&[0x00]).unwrap();
        assert!(ok.parameters.is_empty());
        assert!(ok.properties.is_empty());
    }

    #[test]
    fn authorization_token_parameters_roundtrip_in_requests() {
        let token = crate::auth::bearer_parameter(b"secret").unwrap();
        let bytes =
            encode_publish_namespace_with_parameters(1, &[b"ns"], &[token.clone()]).unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH_NAMESPACE);
        assert_eq!(
            parse_publish_namespace(message.payload)
                .unwrap()
                .parameters,
            vec![token.clone()]
        );

        let bytes =
            encode_subscribe_namespace_with_parameters(2, &[b"ns"], &[token.clone()]).unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE_NAMESPACE);
        assert_eq!(
            parse_namespace_request(message.payload)
                .unwrap()
                .parameters,
            vec![token.clone()]
        );

        let bytes =
            encode_track_status_with_parameters(3, &[b"ns"], b"video", &[token.clone()])
                .unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, TRACK_STATUS);
        assert_eq!(
            parse_track_status(message.payload).unwrap().parameters,
            vec![token.clone()]
        );

        let forward = crate::params::Entry {
            kind: crate::params::FORWARD,
            value: crate::params::Value::Uint8(1),
        };
        let bytes = encode_publish_with_parameters(
            4,
            &[b"ns"],
            b"video",
            7,
            &[forward.clone(), token.clone()],
            &[],
        )
        .unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH);
        assert_eq!(
            parse_publish(message.payload).unwrap().parameters,
            vec![token, forward]
        );
    }

    #[test]
    fn subscribe_ok_body_encoding() {
        let bytes = encode_subscribe_ok(7);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE_OK);
        assert_eq!(
            parse_subscribe_ok_full(message.payload)
                .unwrap()
                .track_alias,
            7
        );
    }

    #[test]
    fn truncated_message_needs_more() {
        let bytes = encode_setup(b"/", b"host:1");
        assert_eq!(parse_message(&bytes[..4]), Err(DecodeError::NeedMore));
    }

    #[test]
    fn subscribe_ok_body() {
        let mut payload = Vec::new();
        varint::put(&mut payload, 5); // track alias
        varint::put(&mut payload, 1); // one parameter
        varint::put(&mut payload, 0x09); // LARGEST_OBJECT
        varint::put(&mut payload, 10);
        varint::put(&mut payload, 3);
        // One track property: type 0x02 (even, varint), value 7.
        varint::put(&mut payload, 0x02);
        varint::put(&mut payload, 7);

        let ok = parse_subscribe_ok_full(&payload).unwrap();
        assert_eq!(ok.track_alias, 5);
        assert_eq!(ok.parameters.len(), 1);
        assert_eq!(
            ok.parameters[0].value,
            crate::params::Value::Location {
                group: 10,
                object: 3
            }
        );
        assert_eq!(ok.properties.len(), 1);
        assert_eq!(ok.properties[0].value, crate::params::Value::VarInt(7));
    }

    #[test]
    fn goaway_fields() {
        let mut payload = Vec::new();
        varint::put(&mut payload, 8);
        payload.extend_from_slice(b"moqt://x");
        varint::put(&mut payload, 500);
        let goaway = parse_goaway(&payload).unwrap();
        assert_eq!(goaway.new_session_uri.as_deref(), Some("moqt://x"));
        assert_eq!(goaway.timeout, 500);

        let mut payload = Vec::new();
        varint::put(&mut payload, 0);
        varint::put(&mut payload, 0);
        let goaway = parse_goaway(&payload).unwrap();
        assert_eq!(goaway.new_session_uri, None);
        assert_eq!(goaway.timeout, 0);
    }

    #[test]
    fn request_error_fields() {
        let mut payload = Vec::new();
        varint::put(&mut payload, 0x10);
        varint::put(&mut payload, 0);
        payload.push(3);
        payload.extend_from_slice(b"bad");

        let error = parse_request_error(&payload).unwrap();
        assert_eq!(error.code, 0x10);
        assert_eq!(error.retry_interval, 0);
        assert_eq!(error.reason, "bad");
    }

    #[test]
    fn subscribe_fields() {
        let bytes = encode_subscribe(0, &[b"moqumoqu"], b"text");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE);

        let payload = message.payload;
        let (request_id, a) = varint::get(payload).unwrap();
        assert_eq!(request_id, 0);
        let (field_count, b) = varint::get(&payload[a..]).unwrap();
        assert_eq!(field_count, 1);
        let (field_len, c) = varint::get(&payload[a + b..]).unwrap();
        let name = &payload[a + b + c..a + b + c + field_len as usize];
        assert_eq!(name, b"moqumoqu");
    }
    #[test]
    fn publish_done_roundtrip() {
        let bytes = encode_publish_done(publish_done_status::TRACK_ENDED, 12, b"done");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH_DONE);
        let done = parse_publish_done(message.payload).unwrap();
        assert_eq!(done.status_code, publish_done_status::TRACK_ENDED);
        assert_eq!(done.stream_count, 12);
        assert_eq!(done.reason, "done");
    }

    #[test]
    fn track_status_roundtrip() {
        let bytes = encode_track_status(9, &[b"moqumoqu"], b"video");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, TRACK_STATUS);
        let status = parse_track_status(message.payload).unwrap();
        assert_eq!(status.request_id, 9);
        assert_eq!(status.namespace, vec![b"moqumoqu".to_vec()]);
        assert_eq!(status.track, b"video");
        assert!(status.parameters.is_empty());
    }

    #[test]
    fn request_update_priority_roundtrip() {
        let bytes = encode_request_update_priority(3, 42);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, REQUEST_UPDATE);
        let update = parse_request_update(message.payload).unwrap();
        assert_eq!(update.request_id, 3);
        assert_eq!(
            update.parameters,
            vec![crate::params::Entry {
                kind: 0x20,
                value: crate::params::Value::Uint8(42),
            }]
        );
    }

    #[test]
    fn request_update_forward_roundtrip() {
        let bytes = encode_request_update_forward(4, false);
        let message = parse_message(&bytes).unwrap();
        let update = parse_request_update(message.payload).unwrap();
        assert_eq!(
            update.parameters,
            vec![crate::params::Entry {
                kind: 0x10,
                value: crate::params::Value::Uint8(0),
            }]
        );
    }

    #[test]
    fn fetch_group_roundtrip() {
        let bytes = encode_fetch_group(5, &[b"moqumoqu"], b"video", 99).unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, FETCH);
        let (request_id, _) = varint::get(message.payload).unwrap();
        assert_eq!(request_id, 5);
    }

    #[test]
    fn fetch_ok_roundtrip() {
        let mut payload = Vec::new();
        payload.push(0);
        crate::varint::put(&mut payload, 7);
        crate::varint::put(&mut payload, 8);
        crate::varint::put(&mut payload, 0);
        let ok = parse_fetch_ok(&payload).unwrap();
        assert!(!ok.end_of_track);
        assert_eq!(ok.end_group, 7);
        assert_eq!(ok.end_object, 8);
        assert!(ok.parameters.is_empty());
    }

    #[test]
    fn subscribe_namespace_roundtrip() {
        let bytes = encode_subscribe_namespace(1, &[b"moqumoqu"]);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE_NAMESPACE);
        let (request_id, _) = varint::get(message.payload).unwrap();
        assert_eq!(request_id, 1);
    }

    #[test]
    fn namespace_roundtrip() {
        let mut payload = Vec::new();
        crate::varint::put(&mut payload, 2);
        crate::varint::put(&mut payload, 4);
        payload.extend_from_slice(b"room");
        crate::varint::put(&mut payload, 5);
        payload.extend_from_slice(b"video");
        let namespace = parse_namespace(&payload).unwrap();
        assert_eq!(namespace.suffix, vec![b"room".to_vec(), b"video".to_vec()]);
        assert!(namespace.parameters.is_empty());
    }

    #[test]
    fn absolute_range_filter_roundtrip() {
        let filter = LocationFilter::AbsoluteRange {
            start_group: 10,
            start_object: 2,
            end_group: 12,
            end_object: 3,
        };
        let mut bytes = Vec::new();
        put_location_filter(&mut bytes, filter).unwrap();
        let (parsed, used) = parse_location_filter(&bytes).unwrap();
        assert_eq!(parsed, filter);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn subscribe_with_absolute_start_filter() {
        let filter = LocationFilter::AbsoluteStart {
            group: 42,
            object: 0,
        };
        let bytes = encode_subscribe_with_filter(1, &[b"moqumoqu"], b"video", filter).unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE);

        let (_, a) = varint::get(message.payload).unwrap();
        let (fields, b) = varint::get(&message.payload[a..]).unwrap();
        let mut offset = a + b;
        for _ in 0..fields {
            let (len, n) = varint::get(&message.payload[offset..]).unwrap();
            offset += n + len as usize;
        }
        let (len, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n + len as usize;
        let (param_count, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        assert_eq!(param_count, 5);

        // FORWARD
        let (delta, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        assert_eq!(delta, 0x10);
        offset += 1;
        // SUBSCRIBER_PRIORITY
        let (delta, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        assert_eq!(delta, 0x10);
        offset += 1;
        // LOCATION_FILTER
        let (delta, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        assert_eq!(delta, 0x01);
        let (parsed, used) = parse_location_filter(&message.payload[offset..]).unwrap();
        offset += used;
        assert_eq!(parsed, filter);
        // GROUP_ORDER
        let (delta, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        assert_eq!(delta, 0x01);
        assert_eq!(message.payload[offset], 1);
    }

    #[test]
    fn relative_start_filter_roundtrip() {
        let filter = LocationFilter::RelativeStart { start_group: 3 };
        let mut bytes = Vec::new();
        put_location_filter(&mut bytes, filter).unwrap();
        let (parsed, _) = parse_location_filter(&bytes).unwrap();
        assert_eq!(parsed, filter);
    }

    #[test]
    fn subscribe_ok_with_largest_object() {
        let bytes = encode_subscribe_ok_with_largest(7, Some((10, 2)));
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE_OK);
        let ok = parse_subscribe_ok_full(message.payload).unwrap();
        assert_eq!(ok.track_alias, 7);
        assert_eq!(
            ok.parameters,
            vec![crate::params::Entry {
                kind: 0x09,
                value: crate::params::Value::Location {
                    group: 10,
                    object: 2,
                },
            }]
        );
    }

    #[test]
    fn request_ok_with_largest_object() {
        let bytes = encode_request_ok_largest(Some((10, 2)));
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, REQUEST_OK);
        let ok = parse_request_ok(message.payload).unwrap();
        assert_eq!(
            ok.parameters,
            vec![crate::params::Entry {
                kind: 0x09,
                value: crate::params::Value::Location {
                    group: 10,
                    object: 2,
                },
            }]
        );
    }

    #[test]
    fn range_with_end_before_start_is_rejected() {
        let filter = LocationFilter::AbsoluteRange {
            start_group: 10,
            start_object: 0,
            end_group: 9,
            end_object: 0,
        };
        assert!(encode_subscribe_with_filter(1, &[b"moqumoqu"], b"video", filter).is_err());
        assert!(encode_fetch_range(1, &[b"moqumoqu"], b"video", 10, 0, 9, 0).is_err());
    }

    #[test]
    fn publish_state_notify_roundtrip() {
        let parameters = [
            crate::params::Entry {
                kind: crate::params::LARGEST_OBJECT,
                value: crate::params::Value::Location {
                    group: 10,
                    object: 2,
                },
            },
            crate::params::Entry {
                kind: crate::params::FORWARD,
                value: crate::params::Value::Uint8(1),
            },
        ];
        let bytes = encode_publish_state_notify(&parameters).unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH_STATE_NOTIFY);
        assert_eq!(
            parse_publish_state_notify(message.payload).unwrap(),
            parameters
        );
    }

    #[test]
    fn publish_skipped_roundtrip() {
        let bytes = encode_publish_skipped(&[b"room"], b"video");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, PUBLISH_SKIPPED);
        assert_eq!(
            parse_publish_skipped(message.payload).unwrap(),
            PublishSkipped {
                namespace_suffix: vec![b"room".to_vec()],
                track: b"video".to_vec(),
            }
        );
    }

    #[test]
    fn subscribe_options_carry_range_filters_and_timeouts() {
        let filter = crate::params::RangeFilter::new(
            1,
            None,
            vec![crate::params::Range {
                start: 10,
                end: Some(20),
            }],
        )
        .unwrap();
        let bytes = encode_subscribe_with_options(
            1,
            &[b"moqumoqu"],
            b"video",
            LocationFilter::NextObject,
            &[(crate::params::OBJECT_ID_FILTER, filter.clone())],
            500,
            1_000,
        )
        .unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE);

        let (_, a) = varint::get(message.payload).unwrap();
        let (fields, b) = varint::get(&message.payload[a..]).unwrap();
        let mut offset = a + b;
        for _ in 0..fields {
            let (len, n) = varint::get(&message.payload[offset..]).unwrap();
            offset += n + len as usize;
        }
        let (len, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n + len as usize;
        let (count, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        let (parameters, _) =
            crate::params::parse_parameters(&message.payload[offset..], count).unwrap();
        assert!(parameters.contains(&crate::params::Entry {
            kind: crate::params::OBJECT_DELIVERY_TIMEOUT,
            value: crate::params::Value::VarInt(500),
        }));
        assert!(parameters.contains(&crate::params::Entry {
            kind: crate::params::SUBGROUP_DELIVERY_TIMEOUT,
            value: crate::params::Value::VarInt(1_000),
        }));
        assert!(parameters.contains(&crate::params::Entry {
            kind: crate::params::OBJECT_ID_FILTER,
            value: crate::params::Value::RangeFilter(filter),
        }));
    }

    #[test]
    fn setup_advertises_filter_and_update_limits() {
        let bytes = encode_setup_with_options(b"/", b"host:1", 32, 4);
        let message = parse_message(&bytes).unwrap();
        let mut options = message.payload;
        let mut kinds = Vec::new();
        let mut previous = 0u64;
        while !options.is_empty() {
            let (delta, a) = varint::get(options).unwrap();
            let kind = previous + delta;
            let consumed = if kind % 2 == 0 {
                let (value, n) = varint::get(&options[a..]).unwrap();
                if kind == OPTION_MAX_FILTER_RANGES {
                    assert_eq!(value, 32);
                }
                if kind == OPTION_MAX_REQUEST_UPDATES {
                    assert_eq!(value, 4);
                }
                a + n
            } else {
                let (len, b) = varint::get(&options[a..]).unwrap();
                a + b + len as usize
            };
            kinds.push(kind);
            previous = kind;
            options = &options[consumed..];
        }
        assert_eq!(
            kinds,
            vec![
                OPTION_PATH,
                OPTION_AUTHORITY,
                OPTION_MAX_FILTER_RANGES,
                OPTION_MAX_REQUEST_UPDATES
            ]
        );
    }

    #[test]
    fn subscribe_fill_parameters_roundtrip() {
        let fill =
            [location_filter_entry(LocationFilter::RelativeStart { start_group: 1 }).unwrap()];
        let bytes = encode_subscribe_with_fill(
            0,
            &[b"moqumoqu"],
            b"video",
            LocationFilter::NextObject,
            &fill,
        )
        .unwrap();
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE);

        let (_, a) = varint::get(message.payload).unwrap();
        let (fields, b) = varint::get(&message.payload[a..]).unwrap();
        let mut offset = a + b;
        for _ in 0..fields {
            let (len, n) = varint::get(&message.payload[offset..]).unwrap();
            offset += n + len as usize;
        }
        let (len, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n + len as usize;
        let (count, n) = varint::get(&message.payload[offset..]).unwrap();
        offset += n;
        let (parameters, _) =
            crate::params::parse_parameters(&message.payload[offset..], count).unwrap();
        let entry = parameters
            .iter()
            .find(|entry| entry.kind == crate::params::FILL_PARAMETERS)
            .unwrap();
        let crate::params::Value::Bytes(inner) = &entry.value else {
            panic!("FILL_PARAMETERS must be bytes");
        };
        assert_eq!(crate::params::parse_fill_parameters(inner).unwrap(), fill);
    }
    #[test]
    fn fetch_ok_encoder_roundtrip() {
        let bytes = encode_fetch_ok_simple(10, 2);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, FETCH_OK);
        let ok = parse_fetch_ok(message.payload).unwrap();
        assert!(!ok.end_of_track);
        assert_eq!(ok.end_group, 10);
        assert_eq!(ok.end_object, 2);
        assert!(ok.parameters.is_empty());
    }

    #[test]
    fn fetch_request_roundtrip() {
        let mut payload = Vec::new();
        varint::put(&mut payload, 0);
        put_namespace(&mut payload, &[b"moqumoqu"]);
        put_tuple_field(&mut payload, b"video");
        varint::put(&mut payload, 0);
        let request = parse_fetch(&payload).unwrap();
        assert_eq!(request.request_id, 0);
        assert_eq!(request.track, b"video");
    }
    #[test]
    fn location_filter_entry_roundtrip() {
        let filter = LocationFilter::AbsoluteRange {
            start_group: 10,
            start_object: 1,
            end_group: 12,
            end_object: 3,
        };
        let entry = location_filter_entry(filter).unwrap();
        assert_eq!(location_filter_from_entry(&entry), Some(filter));
        assert_eq!(
            location_filter_from_value(2, &[5, 6]),
            Some(LocationFilter::AbsoluteStart {
                group: 5,
                object: 6
            })
        );
        assert_eq!(location_filter_from_value(9, &[]), None);
    }

    #[test]
    fn message_classification() {
        assert!(is_known_message(SUBSCRIBE));
        assert!(is_known_message(PUBLISH_SKIPPED));
        assert!(!is_known_message(0x99));
        assert!(is_request_first(FETCH));
        assert!(!is_request_first(REQUEST_UPDATE));
        assert!(is_request(REQUEST_UPDATE));
        assert!(!is_request(SUBSCRIBE_OK));
    }

    #[test]
    fn request_error_roundtrip() {
        let bytes = encode_request_error(request_error_code::NOT_SUPPORTED, 0, b"not supported");
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, REQUEST_ERROR);
        let error = parse_request_error(message.payload).unwrap();
        assert_eq!(error.code, request_error_code::NOT_SUPPORTED);
        assert_eq!(error.retry_interval, 0);
        assert_eq!(error.reason, "not supported");
    }
    #[test]
    fn server_setup_and_goaway_encode() {
        let setup = encode_server_setup();
        let message = parse_message(&setup).unwrap();
        assert_eq!(message.kind, SETUP);
        assert!(message.payload.is_empty());

        let goaway = encode_goaway(Some(b"moqt://new"), 500);
        let message = parse_message(&goaway).unwrap();
        assert_eq!(message.kind, GOAWAY);
        let parsed = parse_goaway(message.payload).unwrap();
        assert_eq!(parsed.new_session_uri.as_deref(), Some("moqt://new"));
        assert_eq!(parsed.timeout, 500);
    }

    #[test]
    fn publish_parsers_roundtrip() {
        let namespace = vec![b"moqumoqu".to_vec()];
        let parameters = [crate::params::Entry {
            kind: crate::params::FORWARD,
            value: crate::params::Value::Uint8(1),
        }];
        let mut payload = Vec::new();
        varint::put(&mut payload, 2);
        put_namespace(&mut payload, &[b"moqumoqu"]);
        put_tuple_field(&mut payload, b"video");
        varint::put(&mut payload, 7);
        put_parameters(&mut payload, &parameters).unwrap();
        put_properties(&mut payload, &[]).unwrap();
        let publish = parse_publish(&payload).unwrap();
        assert_eq!(publish.request_id, 2);
        assert_eq!(publish.namespace, namespace);
        assert_eq!(publish.track, b"video");
        assert_eq!(publish.track_alias, 7);
        assert_eq!(publish.parameters, parameters);

        let mut payload = Vec::new();
        varint::put(&mut payload, 0);
        put_namespace(&mut payload, &[b"moqumoqu"]);
        put_parameters(&mut payload, &[]).unwrap();
        let announce = parse_publish_namespace(&payload).unwrap();
        assert_eq!(announce.request_id, 0);
        assert_eq!(announce.namespace, namespace);
    }
    #[test]
    fn namespace_encoders_roundtrip() {
        let bytes = encode_namespace(&[b"room"]);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, NAMESPACE);
        assert_eq!(
            parse_namespace(message.payload).unwrap().suffix,
            vec![b"room".to_vec()]
        );

        let bytes = encode_namespace_done(&[b"gone"]);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, NAMESPACE_DONE);
        assert_eq!(
            parse_namespace(message.payload).unwrap().suffix,
            vec![b"gone".to_vec()]
        );
    }

    #[test]
    fn namespace_request_roundtrip() {
        let mut payload = Vec::new();
        varint::put(&mut payload, 0);
        put_namespace(&mut payload, &[b"moqumoqu"]);
        put_parameters(&mut payload, &[]).unwrap();
        let request = parse_namespace_request(&payload).unwrap();
        assert_eq!(request.request_id, 0);
        assert_eq!(request.namespace, vec![b"moqumoqu".to_vec()]);
        assert!(request.parameters.is_empty());
    }
    #[test]
    fn server_setup_advertises_token_cache() {
        let bytes = encode_server_setup_with_max_auth_token_cache(4096);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SETUP);
        let (delta, n) = varint::get(message.payload).unwrap();
        assert_eq!(delta, 0x04);
        let (value, _) = varint::get(&message.payload[n..]).unwrap();
        assert_eq!(value, 4096);
    }
    #[test]
    fn setup_limits_roundtrip() {
        let bytes = encode_server_setup_with_limits(4096, 32, 4);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SETUP);
        let options = parse_setup_options(message.payload).unwrap();
        assert_eq!(options.max_auth_token_cache_size, 4096);
        assert_eq!(options.max_filter_ranges, 32);
        assert_eq!(options.max_request_updates, 4);
        assert_eq!(
            options.implementation.as_deref(),
            Some(b"moqumoqu/0.1".as_slice())
        );
    }

    #[test]
    fn subscribe_ok_and_request_ok_carry_track_properties() {
        let properties = [crate::params::Entry {
            kind: 0x02,
            value: crate::params::Value::VarInt(500),
        }];
        let bytes = encode_subscribe_ok_with_largest_and_properties(7, Some((10, 2)), &properties);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, SUBSCRIBE_OK);
        let ok = parse_subscribe_ok_full(message.payload).unwrap();
        assert_eq!(ok.properties, properties);

        let bytes = encode_request_ok_largest_and_properties(Some((10, 2)), &properties);
        let message = parse_message(&bytes).unwrap();
        assert_eq!(message.kind, REQUEST_OK);
        let ok = parse_request_ok(message.payload).unwrap();
        assert_eq!(ok.properties, properties);
    }
}
