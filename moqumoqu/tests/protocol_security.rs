//! Negative and resource-bound tests for the draft-22 parsers.
//!
//! These are separate from interop/conformance happy paths: they feed malformed
//! frames, invalid flag combinations, trailing bytes and overflowing lengths
//! and require a clean decode error rather than acceptance or a panic.

use moqumoqu::{
    DecodeError, InvalidData,
    auth::{AuthError, Token, TokenCache, alias_type},
    control,
    data::{self, object_status},
    datagram,
    fetch::{self, FetchContext, FetchObjectInput},
    params::{self, Entry, Range, RangeFilter, Value},
    varint,
};

fn wire(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    varint::put(&mut out, value);
    out
}

fn push_varint(out: &mut Vec<u8>, value: u64) {
    varint::put(out, value);
}

fn payload_of(bytes: &[u8]) -> Vec<u8> {
    control::parse_message(bytes).unwrap().payload.to_vec()
}

#[test]
fn control_framing_rejects_truncated_and_oversized_headers() {
    assert_eq!(control::parse_message(&[]), Err(DecodeError::NeedMore));
    assert_eq!(control::parse_message(&[0x03]), Err(DecodeError::NeedMore));
    assert_eq!(
        control::parse_message(&[0x03, 0x00]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        control::parse_message(&[0x03, 0xFF, 0xFF, 0x00]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        control::parse_message(&[0xFF; 8]),
        Err(DecodeError::NeedMore)
    );

    // Unknown types parse as frames; classification is what rejects them.
    let bytes = control::encode_message(0x3F, &[1]);
    let message = control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, 0x3F);
    assert_eq!(message.payload, [1]);
    assert!(!control::is_known_message(message.kind));
}

#[test]
fn setup_options_reject_malformed_and_oversized_fields() {
    assert_eq!(
        control::parse_setup_options(&[0x01]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        control::parse_setup_options(&[0x01, 0x02, b'a']),
        Err(DecodeError::NeedMore)
    );
    let mut oversized = vec![0x01];
    push_varint(&mut oversized, u64::from(u16::MAX) + 1);
    assert_eq!(
        control::parse_setup_options(&oversized),
        Err(DecodeError::Invalid)
    );

    let mut overflowing_delta = Vec::new();
    push_varint(&mut overflowing_delta, u64::MAX);
    push_varint(&mut overflowing_delta, 0);
    push_varint(&mut overflowing_delta, 1);
    assert_eq!(
        control::parse_setup_options(&overflowing_delta),
        Err(DecodeError::Invalid)
    );
}

#[test]
fn control_bodies_reject_trailing_data() {
    let mut track_status = payload_of(&control::encode_track_status(0, &[b"ns"], b"t"));
    track_status.push(0);
    assert_eq!(
        control::parse_track_status(&track_status),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        control::parse_fetch(&track_status),
        Err(DecodeError::Invalid)
    );

    let mut update = payload_of(&control::encode_request_update_priority(0, 1));
    update.push(0);
    assert_eq!(
        control::parse_request_update(&update),
        Err(DecodeError::Invalid)
    );

    let mut namespace = payload_of(&control::encode_namespace(&[b"child"]));
    namespace.extend_from_slice(&[0, 0]);
    assert_eq!(
        control::parse_namespace(&namespace),
        Err(DecodeError::Invalid)
    );

    let mut goaway = payload_of(&control::encode_goaway(None, 10));
    goaway.push(0);
    assert_eq!(control::parse_goaway(&goaway), Err(DecodeError::Invalid));

    let mut request_error = payload_of(&control::encode_request_error(1, 0, b"bad"));
    request_error.push(0);
    assert_eq!(
        control::parse_request_error(&request_error),
        Err(DecodeError::Invalid)
    );

    let mut publish_done = payload_of(&control::encode_publish_done(0, 1, b"done"));
    publish_done.push(0);
    assert_eq!(
        control::parse_publish_done(&publish_done),
        Err(DecodeError::Invalid)
    );

    let mut namespace_request = payload_of(&control::encode_subscribe_namespace(0, &[b"ns"]));
    namespace_request.push(0);
    assert_eq!(
        control::parse_namespace_request(&namespace_request),
        Err(DecodeError::Invalid)
    );

    let mut publish_namespace = payload_of(&control::encode_publish_namespace(0, &[b"ns"]));
    publish_namespace.push(0);
    assert_eq!(
        control::parse_publish_namespace(&publish_namespace),
        Err(DecodeError::Invalid)
    );

    let mut skipped = payload_of(&control::encode_publish_skipped(&[b"a"], b"t"));
    skipped.push(0);
    assert_eq!(
        control::parse_publish_skipped(&skipped),
        Err(DecodeError::Invalid)
    );

    let notify = control::encode_publish_state_notify(&[Entry {
        kind: params::FORWARD,
        value: Value::Uint8(1),
    }])
    .unwrap();
    let mut notify_payload = payload_of(&notify);
    notify_payload.push(0);
    assert_eq!(
        control::parse_publish_state_notify(&notify_payload),
        Err(DecodeError::Invalid)
    );

    let mut fill = params::encode_fill_parameters(&[Entry {
        kind: params::FILL_TIMEOUT,
        value: Value::VarInt(1),
    }])
    .unwrap();
    let valid_fill = fill.clone();
    assert!(params::parse_fill_parameters(&valid_fill).is_ok());
    fill.push(0);
    assert_eq!(
        params::parse_fill_parameters(&fill),
        Err(DecodeError::Invalid)
    );
}

#[test]
fn control_bodies_reject_disallowed_and_malformed_fields() {
    // PUBLISH_STATE_NOTIFY may only carry its three defined parameters.
    let mut payload = Vec::new();
    push_varint(&mut payload, 1);
    payload.extend_from_slice(
        &params::encode_parameters(&[Entry {
            kind: params::SUBSCRIBER_PRIORITY,
            value: Value::Uint8(1),
        }])
        .unwrap(),
    );
    assert_eq!(
        control::parse_publish_state_notify(&payload),
        Err(DecodeError::Invalid)
    );

    // FILL_PARAMETERS only allows Section 9.20.15 parameter types.
    let fill = params::encode_fill_parameters(&[Entry {
        kind: params::OBJECT_DELIVERY_TIMEOUT,
        value: Value::VarInt(5),
    }])
    .unwrap();
    assert_eq!(
        params::parse_fill_parameters(&fill),
        Err(DecodeError::Invalid)
    );

    assert_eq!(
        control::parse_fetch_ok(&[2, 0, 0]),
        Err(DecodeError::Invalid)
    );

    let mut long_uri = Vec::new();
    push_varint(&mut long_uri, 8_193);
    assert_eq!(control::parse_goaway(&long_uri), Err(DecodeError::Invalid));

    let mut huge_reason = Vec::new();
    push_varint(&mut huge_reason, 1);
    push_varint(&mut huge_reason, 0);
    push_varint(&mut huge_reason, u64::MAX);
    assert_eq!(
        control::parse_request_error(&huge_reason),
        Err(DecodeError::Invalid)
    );
    let mut huge_done_reason = Vec::new();
    push_varint(&mut huge_done_reason, 0);
    push_varint(&mut huge_done_reason, 1);
    push_varint(&mut huge_done_reason, u64::MAX);
    assert_eq!(
        control::parse_publish_done(&huge_done_reason),
        Err(DecodeError::Invalid)
    );

    let mut truncated = Vec::new();
    push_varint(&mut truncated, 1);
    push_varint(&mut truncated, 0);
    push_varint(&mut truncated, 5);
    truncated.extend_from_slice(b"ab");
    assert_eq!(
        control::parse_request_error(&truncated),
        Err(DecodeError::NeedMore)
    );

    let mut namespace = Vec::new();
    push_varint(&mut namespace, 0);
    push_varint(&mut namespace, 1);
    push_varint(&mut namespace, u64::MAX);
    assert_eq!(
        control::parse_publish_namespace(&namespace),
        Err(DecodeError::Invalid)
    );

    let mut publish = Vec::new();
    push_varint(&mut publish, 0);
    push_varint(&mut publish, 0);
    push_varint(&mut publish, u64::MAX);
    assert_eq!(control::parse_publish(&publish), Err(DecodeError::Invalid));
}

#[test]
fn parameters_and_properties_reject_malformed_lists() {
    assert_eq!(
        params::parse_parameters(&[0x02, 0x80], 1),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        params::parse_parameters(&[0x03, 0x05, 1, 2], 1),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        params::parse_parameters(&[0x17], 1),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(params::parse_parameters(&[], 1), Err(DecodeError::NeedMore));
    let one = params::encode_parameters(&[Entry {
        kind: params::FORWARD,
        value: Value::Uint8(1),
    }])
    .unwrap();
    assert_eq!(
        params::parse_parameters(&one, 2),
        Err(DecodeError::NeedMore)
    );

    let mut overflowing = Vec::new();
    push_varint(&mut overflowing, u64::MAX);
    push_varint(&mut overflowing, 0);
    push_varint(&mut overflowing, 1);
    assert_eq!(
        params::parse_parameters(&overflowing, 2),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        params::parse_properties(&overflowing),
        Err(DecodeError::Invalid)
    );

    assert_eq!(
        params::parse_properties(&[0x02]),
        Err(DecodeError::NeedMore)
    );
    let mut oversized_property = vec![0x03];
    push_varint(&mut oversized_property, u64::from(u16::MAX) + 1);
    assert_eq!(
        params::parse_properties(&oversized_property),
        Err(DecodeError::Invalid)
    );
    let mut truncated_property = vec![0x03];
    push_varint(&mut truncated_property, 5);
    truncated_property.extend_from_slice(b"ab");
    assert_eq!(
        params::parse_properties(&truncated_property),
        Err(DecodeError::NeedMore)
    );

    // Property shapes are parity-only: even = varint, odd = bytes.
    assert_eq!(
        params::encode_properties(&[Entry {
            kind: 0x02,
            value: Value::Bytes(b"x".to_vec()),
        }]),
        Err(InvalidData)
    );
    assert_eq!(
        params::encode_properties(&[Entry {
            kind: 0x03,
            value: Value::VarInt(1),
        }]),
        Err(InvalidData)
    );
    assert_eq!(
        params::encode_properties(&[
            Entry {
                kind: 0x03,
                value: Value::Bytes(b"x".to_vec()),
            },
            Entry {
                kind: 0x02,
                value: Value::VarInt(1),
            },
        ]),
        Err(InvalidData)
    );
    assert_eq!(
        params::encode_parameters(&[
            Entry {
                kind: 0x03,
                value: Value::Bytes(b"x".to_vec()),
            },
            Entry {
                kind: 0x02,
                value: Value::VarInt(1),
            },
        ]),
        Err(InvalidData)
    );

    // Oversized byte-string values inside parameters.
    let mut token_param = Vec::new();
    push_varint(&mut token_param, params::AUTHORIZATION_TOKEN);
    push_varint(&mut token_param, u64::from(u16::MAX) + 1);
    assert_eq!(
        params::parse_parameters(&token_param, 1),
        Err(DecodeError::Invalid)
    );
    let mut range_param = Vec::new();
    push_varint(&mut range_param, params::SUBGROUP_FILTER);
    push_varint(&mut range_param, u64::from(u16::MAX) + 1);
    assert_eq!(
        params::parse_parameters(&range_param, 1),
        Err(DecodeError::Invalid)
    );
}

#[test]
fn location_parser_rejects_bad_kinds_truncation_and_overflow() {
    assert_eq!(
        control::parse_location_filter(&[]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        control::parse_location_filter(&wire(6)),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        control::parse_location_filter(&wire(1)),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        control::parse_location_filter(&wire(2)),
        Err(DecodeError::NeedMore)
    );

    let mut overflow = wire(3);
    overflow.extend(wire(1));
    overflow.extend(wire(0));
    overflow.extend(wire(u64::MAX));
    assert_eq!(
        control::parse_location_filter(&overflow),
        Err(DecodeError::Invalid)
    );

    let mut bad_filter = Vec::new();
    push_varint(&mut bad_filter, params::LOCATION_FILTER);
    push_varint(&mut bad_filter, 6);
    assert_eq!(
        params::parse_parameters(&bad_filter, 1),
        Err(DecodeError::Invalid)
    );
}

#[test]
fn range_filter_encoding_never_panics_on_invalid_structs() {
    let cases = [
        RangeFilter {
            set_id: 1,
            property_type: None,
            ranges: vec![Range {
                start: 5,
                end: Some(3),
            }],
        },
        RangeFilter {
            set_id: 1,
            property_type: None,
            ranges: vec![
                Range {
                    start: 5,
                    end: Some(10),
                },
                Range {
                    start: 7,
                    end: Some(8),
                },
            ],
        },
        RangeFilter {
            set_id: 1,
            property_type: None,
            ranges: vec![
                Range {
                    start: 0,
                    end: None,
                },
                Range {
                    start: 1,
                    end: Some(2),
                },
            ],
        },
        RangeFilter {
            set_id: 1,
            property_type: Some(3),
            ranges: vec![Range {
                start: 0,
                end: Some(1),
            }],
        },
    ];
    for filter in cases {
        assert_eq!(filter.encode_body(), Err(InvalidData));
    }

    assert_eq!(
        RangeFilter::parse_body(params::SUBGROUP_FILTER, &[]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        RangeFilter::parse_body(params::OBJECT_PROPERTY_FILTER, &[1]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        RangeFilter::parse_body(params::OBJECT_PROPERTY_FILTER, &[1, 3]),
        Err(DecodeError::Invalid)
    );
    assert!(
        RangeFilter::new(
            1,
            None,
            vec![Range {
                start: 0,
                end: None
            }]
        )
        .and_then(|filter| filter.encode_body())
        .is_ok()
    );
}

#[test]
fn subgroup_headers_reject_invalid_kinds_and_truncation() {
    for bytes in [
        vec![0x00, 0, 0],
        vec![0x90, 0, 0],
        vec![0x16, 0, 0],
        wire(0x100),
    ] {
        assert_eq!(
            data::parse_subgroup_header(&bytes),
            Err(DecodeError::Invalid),
            "bytes {bytes:?}"
        );
    }

    let valid = data::encode_subgroup_header(2, 7, 200, true);
    for prefix in 0..valid.len() {
        assert_eq!(
            data::parse_subgroup_header(&valid[..prefix]),
            Err(DecodeError::NeedMore),
            "prefix {prefix}"
        );
    }
}

#[test]
fn objects_reject_overflow_invalid_statuses_and_truncation() {
    assert_eq!(
        data::parse_object(&[0], Some(u64::MAX), false),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        data::parse_object_header(&[0], Some(u64::MAX), false),
        Err(DecodeError::Invalid)
    );

    let mut unknown_status = Vec::new();
    push_varint(&mut unknown_status, 0);
    push_varint(&mut unknown_status, 0);
    push_varint(&mut unknown_status, 5);
    assert_eq!(
        data::parse_object(&unknown_status, None, false),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        data::parse_object_header(&unknown_status, None, false),
        Err(DecodeError::Invalid)
    );

    // Non-normal status objects cannot carry properties.
    let mut props_on_end = Vec::new();
    push_varint(&mut props_on_end, 0);
    push_varint(&mut props_on_end, 2);
    props_on_end.extend_from_slice(&data::encode_loc_timestamp(1));
    push_varint(&mut props_on_end, 0);
    push_varint(&mut props_on_end, object_status::END_OF_GROUP);
    assert_eq!(
        data::parse_object(&props_on_end, None, true),
        Err(DecodeError::Invalid)
    );

    let mut oversized_props = Vec::new();
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, u64::from(u16::MAX) + 1);
    assert_eq!(
        data::parse_object(&oversized_props, None, true),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        data::parse_object_header(&oversized_props, None, true),
        Err(DecodeError::Invalid)
    );

    let mut bad_properties = Vec::new();
    push_varint(&mut bad_properties, 0);
    push_varint(&mut bad_properties, 1);
    bad_properties.push(0x10);
    assert_eq!(
        data::parse_object(&bad_properties, None, true),
        Err(DecodeError::NeedMore)
    );

    let mut truncated_payload = Vec::new();
    push_varint(&mut truncated_payload, 0);
    push_varint(&mut truncated_payload, 5);
    truncated_payload.extend_from_slice(b"ab");
    assert_eq!(
        data::parse_object(&truncated_payload, None, false),
        Err(DecodeError::NeedMore)
    );

    let mut huge_payload = Vec::new();
    push_varint(&mut huge_payload, 0);
    push_varint(&mut huge_payload, u64::MAX);
    assert_eq!(
        data::parse_object(&huge_payload, None, false),
        Err(DecodeError::Invalid)
    );
    match data::parse_object_header(&huge_payload, None, false) {
        Ok(header) => assert_eq!(header.payload_len, Some(usize::MAX)),
        Err(error) => assert_eq!(error, DecodeError::Invalid),
    }
}

#[test]
fn datagrams_reject_invalid_flags_statuses_and_truncation() {
    for bytes in [wire(0x10), wire(0x80), wire(0xC0), wire(0x100)] {
        assert_eq!(
            datagram::parse_datagram(&bytes),
            Err(DecodeError::Invalid),
            "bytes {bytes:?}"
        );
    }
    assert_eq!(
        datagram::parse_datagram(&wire(0x22)),
        Err(DecodeError::Invalid)
    );

    let mut zero_properties = Vec::new();
    push_varint(&mut zero_properties, 0x0D);
    push_varint(&mut zero_properties, 0);
    push_varint(&mut zero_properties, 0);
    push_varint(&mut zero_properties, 0);
    assert_eq!(
        datagram::parse_datagram(&zero_properties),
        Err(DecodeError::Invalid)
    );

    let mut unknown_status = Vec::new();
    push_varint(&mut unknown_status, 0x2C);
    push_varint(&mut unknown_status, 0);
    push_varint(&mut unknown_status, 0);
    push_varint(&mut unknown_status, 5);
    assert_eq!(
        datagram::parse_datagram(&unknown_status),
        Err(DecodeError::Invalid)
    );

    let mut props_on_end = Vec::new();
    push_varint(&mut props_on_end, 0x2D);
    push_varint(&mut props_on_end, 0);
    push_varint(&mut props_on_end, 0);
    push_varint(&mut props_on_end, 2);
    props_on_end.extend_from_slice(&data::encode_loc_timestamp(1));
    push_varint(&mut props_on_end, object_status::END_OF_GROUP);
    assert_eq!(
        datagram::parse_datagram(&props_on_end),
        Err(DecodeError::Invalid)
    );

    let mut oversized_props = Vec::new();
    push_varint(&mut oversized_props, 0x0D);
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, u64::from(u16::MAX) + 1);
    assert_eq!(
        datagram::parse_datagram(&oversized_props),
        Err(DecodeError::Invalid)
    );

    let mut truncated_props = Vec::new();
    push_varint(&mut truncated_props, 0x0D);
    push_varint(&mut truncated_props, 0);
    push_varint(&mut truncated_props, 0);
    push_varint(&mut truncated_props, 2);
    truncated_props.push(0x10);
    assert_eq!(
        datagram::parse_datagram(&truncated_props),
        Err(DecodeError::NeedMore)
    );

    for bytes in [
        wire(0x00),
        {
            let mut b = wire(0x00);
            push_varint(&mut b, 0);
            b
        },
        {
            let mut b = wire(0x00);
            push_varint(&mut b, 0);
            push_varint(&mut b, 0);
            b
        },
        {
            let mut b = wire(0x00);
            push_varint(&mut b, 0);
            push_varint(&mut b, 0);
            push_varint(&mut b, 0);
            b
        },
        {
            let mut b = wire(0x2C);
            push_varint(&mut b, 0);
            push_varint(&mut b, 0);
            b
        },
    ] {
        assert_eq!(
            datagram::parse_datagram(&bytes),
            Err(DecodeError::NeedMore),
            "bytes {bytes:?}"
        );
    }
}

#[test]
fn fetch_headers_and_objects_reject_invalid_flags_and_truncation() {
    assert_eq!(fetch::parse_fetch_header(&[]), Err(DecodeError::NeedMore));
    assert_eq!(
        fetch::parse_fetch_header(&[0x04, 0]),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        fetch::parse_fetch_header(&[0x05]),
        Err(DecodeError::NeedMore)
    );

    for bytes in [wire(0x80), wire(0x100)] {
        assert_eq!(
            fetch::parse_fetch_object(&bytes, None),
            Err(DecodeError::Invalid),
            "bytes {bytes:?}"
        );
    }
    for flags in [0x00_u64, 0x10, 0x20, 0x40] {
        assert_eq!(
            fetch::parse_fetch_object(&wire(flags), None),
            Err(DecodeError::Invalid),
            "flags {flags:#x}"
        );
    }
    assert_eq!(
        fetch::parse_fetch_object(&wire(0x1C), None),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        fetch::parse_fetch_object(&[0x1D, 0x00], None),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        fetch::parse_fetch_object(&[0x1E, 0x00], None),
        Err(DecodeError::Invalid)
    );
    assert_eq!(
        fetch::parse_fetch_object(&[0x1F, 0x00], None),
        Err(DecodeError::NeedMore)
    );

    let max_group = FetchContext {
        group_id: u64::MAX,
        subgroup_id: None,
        object_id: 0,
        publisher_priority: Some(200),
    };
    assert_eq!(
        fetch::parse_fetch_object(&[0x1C, 0x00], Some(&max_group)),
        Err(DecodeError::Invalid)
    );

    let max_object = FetchContext {
        group_id: 10,
        subgroup_id: Some(0),
        object_id: u64::MAX,
        publisher_priority: Some(1),
    };
    assert_eq!(
        fetch::parse_fetch_object(&[0x14, 0x01], Some(&max_object)),
        Err(DecodeError::Invalid)
    );

    let mut oversized_props = Vec::new();
    push_varint(&mut oversized_props, 0x3C);
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, 0);
    push_varint(&mut oversized_props, u64::from(u16::MAX) + 1);
    assert_eq!(
        fetch::parse_fetch_object(&oversized_props, None),
        Err(DecodeError::Invalid)
    );

    let mut truncated_payload = Vec::new();
    push_varint(&mut truncated_payload, 0x1C);
    push_varint(&mut truncated_payload, 0);
    push_varint(&mut truncated_payload, 0);
    push_varint(&mut truncated_payload, 0);
    push_varint(&mut truncated_payload, 5);
    truncated_payload.push(b'x');
    assert_eq!(
        fetch::parse_fetch_object(&truncated_payload, None),
        Err(DecodeError::NeedMore)
    );

    let input = FetchObjectInput {
        group_id: 10,
        object_id: 0,
        subgroup_id: None,
        publisher_priority: 200,
        properties: &[],
        payload: b"a",
        datagram: true,
    };
    let (bytes, context) = fetch::encode_fetch_object(input, None, false).unwrap();
    for prefix in 0..bytes.len() - 1 {
        assert!(
            fetch::parse_fetch_object(&bytes[..prefix], None).is_err(),
            "prefix {prefix}"
        );
    }
    assert!(fetch::parse_fetch_object(&bytes, Some(&context)).is_ok());
}

#[test]
fn auth_tokens_reject_invalid_shapes_and_bound_the_cache() {
    assert_eq!(Token::parse(&[]), Err(DecodeError::NeedMore));
    assert_eq!(Token::parse(&[0x09]), Err(DecodeError::Invalid));
    assert_eq!(Token::parse(&[0x00, 0x05, 0x00]), Err(DecodeError::Invalid));
    assert_eq!(Token::parse(&[0x02]), Err(DecodeError::NeedMore));
    assert_eq!(Token::parse(&[0x03]), Err(DecodeError::NeedMore));

    let invalid_tokens = [
        Token {
            alias_type: 9,
            token_alias: None,
            token_type: None,
            token_value: Vec::new(),
        },
        Token {
            alias_type: alias_type::REGISTER,
            token_alias: Some(1),
            token_type: None,
            token_value: Vec::new(),
        },
        Token {
            alias_type: alias_type::DELETE,
            token_alias: Some(1),
            token_type: None,
            token_value: vec![1],
        },
        Token {
            alias_type: alias_type::DELETE,
            token_alias: None,
            token_type: None,
            token_value: Vec::new(),
        },
    ];
    for token in invalid_tokens {
        assert_eq!(token.encode(), Err(InvalidData));
    }

    let mut cache = TokenCache::new(17);
    cache.register(1, 0x10, b"").unwrap();
    assert_eq!(
        cache.register(2, 0x10, b"x").unwrap_err(),
        AuthError::CacheFull
    );
    assert_eq!(
        cache.register(1, 0x10, b"").unwrap_err(),
        AuthError::DuplicateAlias
    );
    assert_eq!(cache.delete(1), Ok(()));
    assert_eq!(cache.delete(1), Err(AuthError::UnknownAlias));
    cache.register(2, 0x10, b"x").unwrap();
    assert_eq!(cache.use_alias(2), Ok((0x10, b"x".as_slice())));

    // Direct USE_VALUE tokens still work when aliases are disabled.
    let mut no_aliases = TokenCache::new(0);
    assert_eq!(
        no_aliases.resolve(&Token::use_value(0x10, b"raw")).unwrap(),
        Some((0x10, b"raw".to_vec()))
    );
}
