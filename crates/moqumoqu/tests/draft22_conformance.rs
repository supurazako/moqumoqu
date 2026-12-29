//! Wire-format conformance checks for the draft-22 subset implemented here.
//!
//! These tests are independent of the interop runner: they lock down field
//! ordering, flag bits, delta encodings, table values and validation rules.

use moqumoqu::DecodeError;

fn encoded(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    moqumoqu::varint::put(&mut out, value);
    out
}

fn find<'a>(entries: &'a [moqumoqu::params::Entry], kind: u64) -> &'a moqumoqu::params::Entry {
    entries
        .iter()
        .find(|entry| entry.kind == kind)
        .unwrap_or_else(|| panic!("missing parameter {kind:#x} in {entries:?}"))
}

#[test]
fn varint_wire_vectors_cover_all_lengths() {
    assert_eq!(encoded(0), [0x00]);
    assert_eq!(encoded(127), [0x7F]);
    assert_eq!(encoded(128), [0x80, 0x80]);
    assert_eq!(encoded(16_383), [0xBF, 0xFF]);
    assert_eq!(encoded(16_384), [0xC0, 0x40, 0x00]);
    assert_eq!(
        encoded((1u64 << 56) - 1),
        [0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
    );
    assert_eq!(
        encoded(1u64 << 56),
        [0xFF, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
    );
    assert_eq!(
        encoded(u64::MAX),
        [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
    );

    for value in [0, 1, 127, 128, 16_383, 16_384, (1 << 56) - 1, u64::MAX] {
        let bytes = encoded(value);
        assert_eq!(bytes.len(), moqumoqu::varint::encoded_len(value));
        assert_eq!(
            moqumoqu::varint::get(&bytes),
            Ok((value, bytes.len())),
            "value {value}"
        );
    }
    for length in 1..=8 {
        let max = (1u64 << (7 * length)) - 1;
        assert_eq!(moqumoqu::varint::encoded_len(max), length);
        assert_eq!(
            interpreted_prefix(&encoded(max)),
            length - 1,
            "prefix for {max}"
        );
    }

    assert!(moqumoqu::varint::get(&[]).is_err());
    assert!(moqumoqu::varint::get(&[0x80]).is_err());
    assert!(moqumoqu::varint::get(&[0xFF; 8]).is_err());
    assert_eq!(moqumoqu::varint::get(&[0xFF; 9]), Ok((u64::MAX, 9)));
}

fn interpreted_prefix(bytes: &[u8]) -> usize {
    bytes[0].leading_ones() as usize
}

#[test]
fn control_framing_and_table5_values() {
    let bytes = moqumoqu::control::encode_message(moqumoqu::control::SETUP, &[1, 2, 3]);
    // 0x2F00 is a two-byte varint (0xAF 0x00), then a big-endian u16 length.
    assert_eq!(bytes, [0xAF, 0x00, 0x00, 0x03, 1, 2, 3]);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SETUP);
    assert_eq!(message.payload, [1, 2, 3]);
    assert_eq!(message.consumed, bytes.len());

    // Coalesced messages leave the second one for the next parse.
    let mut stream = bytes.clone();
    stream.extend_from_slice(&moqumoqu::control::encode_request_ok());
    let first = moqumoqu::control::parse_message(&stream).unwrap();
    assert_eq!(first.consumed, bytes.len());
    let second = moqumoqu::control::parse_message(&stream[first.consumed..]).unwrap();
    assert_eq!(second.kind, moqumoqu::control::REQUEST_OK);
    assert_eq!(second.payload, [0]);

    for prefix in 0..bytes.len() {
        assert_eq!(
            moqumoqu::control::parse_message(&bytes[..prefix]),
            Err(DecodeError::NeedMore)
        );
    }

    let table5 = [
        (moqumoqu::control::SETUP, 0x2F00),
        (moqumoqu::control::GOAWAY, 0x10),
        (moqumoqu::control::SUBSCRIBE, 0x03),
        (moqumoqu::control::SUBSCRIBE_OK, 0x04),
        (moqumoqu::control::REQUEST_ERROR, 0x05),
        (moqumoqu::control::REQUEST_OK, 0x07),
        (moqumoqu::control::PUBLISH_NAMESPACE, 0x06),
        (moqumoqu::control::PUBLISH, 0x1D),
        (moqumoqu::control::PUBLISH_DONE, 0x0B),
        (moqumoqu::control::PUBLISH_STATE_NOTIFY, 0x22),
        (moqumoqu::control::PUBLISH_SKIPPED, 0x0F),
        (moqumoqu::control::TRACK_STATUS, 0x0D),
        (moqumoqu::control::REQUEST_UPDATE, 0x02),
        (moqumoqu::control::FETCH, 0x16),
        (moqumoqu::control::FETCH_OK, 0x18),
        (moqumoqu::control::SUBSCRIBE_NAMESPACE, 0x50),
        (moqumoqu::control::SUBSCRIBE_TRACKS, 0x51),
        (moqumoqu::control::NAMESPACE, 0x08),
        (moqumoqu::control::NAMESPACE_DONE, 0x0E),
    ];
    for (kind, wire) in table5 {
        assert_eq!(kind, wire);
        assert!(moqumoqu::control::is_known_message(kind));
    }
    assert!(!moqumoqu::control::is_known_message(0));
    assert!(!moqumoqu::control::is_known_message(0x3F));
    assert!(!moqumoqu::control::is_known_message(u64::MAX));
}

#[test]
fn request_classification_follows_stream_rules() {
    for kind in [
        moqumoqu::control::SUBSCRIBE,
        moqumoqu::control::PUBLISH,
        moqumoqu::control::FETCH,
        moqumoqu::control::TRACK_STATUS,
        moqumoqu::control::PUBLISH_NAMESPACE,
        moqumoqu::control::SUBSCRIBE_NAMESPACE,
        moqumoqu::control::SUBSCRIBE_TRACKS,
    ] {
        assert!(moqumoqu::control::is_request_first(kind), "{kind:#x}");
        assert!(moqumoqu::control::is_request(kind), "{kind:#x}");
    }
    assert!(moqumoqu::control::is_request(
        moqumoqu::control::REQUEST_UPDATE
    ));
    assert!(!moqumoqu::control::is_request_first(
        moqumoqu::control::REQUEST_UPDATE
    ));
    for kind in [
        moqumoqu::control::SETUP,
        moqumoqu::control::GOAWAY,
        moqumoqu::control::SUBSCRIBE_OK,
        moqumoqu::control::REQUEST_ERROR,
        moqumoqu::control::REQUEST_OK,
        moqumoqu::control::PUBLISH_DONE,
        moqumoqu::control::PUBLISH_STATE_NOTIFY,
        moqumoqu::control::PUBLISH_SKIPPED,
        moqumoqu::control::FETCH_OK,
        moqumoqu::control::NAMESPACE,
        moqumoqu::control::NAMESPACE_DONE,
    ] {
        assert!(!moqumoqu::control::is_request_first(kind), "{kind:#x}");
        assert!(!moqumoqu::control::is_request(kind), "{kind:#x}");
    }
}

#[test]
fn setup_options_use_delta_types_and_ignore_extensions() {
    let bytes = moqumoqu::control::encode_setup(b"/", b"relay.example:4443");
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SETUP);
    let options = moqumoqu::control::parse_setup_options(message.payload).unwrap();
    assert_eq!(options.path.as_deref(), Some(b"/".as_slice()));
    assert_eq!(
        options.authority.as_deref(),
        Some(b"relay.example:4443".as_slice())
    );
    assert_eq!(options.max_filter_ranges, 0);
    assert_eq!(options.max_request_updates, 0);

    let bytes = moqumoqu::control::encode_setup_with_options(b"/", b"host:1", 32, 4);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let options = moqumoqu::control::parse_setup_options(message.payload).unwrap();
    assert_eq!(options.max_filter_ranges, 32);
    assert_eq!(options.max_request_updates, 4);

    let bytes = moqumoqu::control::encode_server_setup_with_limits(1024, 16, 2);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let mut payload = message.payload.to_vec();
    // Server options end at type 0x08; append unknown even (0x0A) and odd
    // (0x0B) options. Unknown options must be skipped without failing.
    moqumoqu::varint::put(&mut payload, 2);
    moqumoqu::varint::put(&mut payload, 7);
    moqumoqu::varint::put(&mut payload, 1);
    moqumoqu::varint::put(&mut payload, 3);
    payload.extend_from_slice(b"ext");
    let options = moqumoqu::control::parse_setup_options(&payload).unwrap();
    assert_eq!(options.max_auth_token_cache_size, 1024);
    assert_eq!(options.max_filter_ranges, 16);
    assert_eq!(options.max_request_updates, 2);
    assert_eq!(
        options.implementation.as_deref(),
        Some(b"moqumoqu/0.1".as_slice())
    );

    let empty = moqumoqu::control::parse_setup_options(&[]).unwrap();
    assert_eq!(empty, moqumoqu::control::SetupOptions::default());
}

#[test]
fn location_filters_roundtrip_with_end_group_deltas() {
    use moqumoqu::control::LocationFilter;

    let filters = [
        LocationFilter::None,
        LocationFilter::RelativeStart { start_group: 1 },
        LocationFilter::AbsoluteStart {
            group: 2,
            object: 3,
        },
        LocationFilter::AbsoluteStartGroupEnd {
            start_group: 4,
            start_object: 5,
            end_group: 9,
        },
        LocationFilter::AbsoluteRange {
            start_group: 10,
            start_object: 2,
            end_group: 15,
            end_object: 7,
        },
        LocationFilter::NextObject,
    ];
    for filter in filters {
        let entry = moqumoqu::control::location_filter_entry(filter).unwrap();
        assert_eq!(
            moqumoqu::control::location_filter_from_entry(&entry),
            Some(filter)
        );
        let bytes = moqumoqu::params::encode_parameters(&[entry]).unwrap();
        let (parsed, used) = moqumoqu::params::parse_parameters(&bytes, 1).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(
            moqumoqu::control::location_filter_from_entry(&parsed[0]),
            Some(filter)
        );
    }

    let group_end =
        moqumoqu::control::location_filter_entry(LocationFilter::AbsoluteStartGroupEnd {
            start_group: 4,
            start_object: 5,
            end_group: 9,
        })
        .unwrap();
    assert_eq!(
        group_end.value,
        moqumoqu::params::Value::Filter {
            kind: 3,
            fields: vec![4, 5, 5],
        }
    );
    let range = moqumoqu::control::location_filter_entry(LocationFilter::AbsoluteRange {
        start_group: 10,
        start_object: 2,
        end_group: 15,
        end_object: 7,
    })
    .unwrap();
    assert_eq!(
        range.value,
        moqumoqu::params::Value::Filter {
            kind: 4,
            fields: vec![10, 2, 5, 7],
        }
    );

    let mut wrong_kind = group_end.clone();
    wrong_kind.kind = moqumoqu::params::OBJECT_DELIVERY_TIMEOUT;
    assert_eq!(
        moqumoqu::control::location_filter_from_entry(&wrong_kind),
        None
    );
    assert_eq!(
        moqumoqu::control::location_filter_from_value(3, &[4, 5]),
        None
    );
    assert_eq!(
        moqumoqu::control::location_filter_from_value(3, &[u64::MAX, 0, 1]),
        None
    );
    assert!(
        moqumoqu::control::location_filter_entry(LocationFilter::AbsoluteStartGroupEnd {
            start_group: 10,
            start_object: 0,
            end_group: 3,
        })
        .is_err()
    );

    let bytes = moqumoqu::control::encode_fetch_group(2, &[b"ns"], b"track", 7).unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::FETCH);
    let fetch = moqumoqu::control::parse_fetch(message.payload).unwrap();
    assert_eq!(fetch.request_id, 2);
    assert_eq!(
        moqumoqu::control::location_filter_from_entry(&fetch.parameters[0]),
        Some(LocationFilter::AbsoluteStartGroupEnd {
            start_group: 7,
            start_object: 0,
            end_group: 7,
        })
    );

    let bytes = moqumoqu::control::encode_fetch_range(4, &[b"ns"], b"track", 3, 4, 10, 2).unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let fetch = moqumoqu::control::parse_fetch(message.payload).unwrap();
    assert_eq!(
        moqumoqu::control::location_filter_from_entry(&fetch.parameters[0]),
        Some(LocationFilter::AbsoluteRange {
            start_group: 3,
            start_object: 4,
            end_group: 10,
            end_object: 2,
        })
    );
    assert!(moqumoqu::control::encode_fetch_range(4, &[b"ns"], b"track", 10, 0, 3, 0).is_err());
}

#[test]
fn range_filter_wire_format_validation_and_matching() {
    use moqumoqu::params::{
        OBJECT_PROPERTY_FILTER, PRIORITY_FILTER, Range, RangeFilter, SUBGROUP_FILTER,
    };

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
    // SetID, Start=3, End delta=2, next Start delta=5, End delta=5.
    assert_eq!(body, [1, 3, 2, 5, 5]);
    assert_eq!(
        RangeFilter::parse_body(SUBGROUP_FILTER, &body).unwrap(),
        filter
    );
    assert!(filter.matches(3));
    assert!(filter.matches(5));
    assert!(filter.matches(10));
    assert!(filter.matches(15));
    assert!(!filter.matches(2));
    assert!(!filter.matches(6));
    assert!(!filter.matches(9));
    assert!(!filter.matches(16));

    let open = RangeFilter::new(
        2,
        Some(0x40),
        vec![
            Range {
                start: 1,
                end: Some(2),
            },
            Range {
                start: 7,
                end: None,
            },
        ],
    )
    .unwrap();
    let body = open.encode_body().unwrap();
    // SetID, Property Type, Start=1, End delta=1, Start delta=5, open end.
    assert_eq!(body, [2, 0x40, 1, 1, 5]);
    assert_eq!(
        RangeFilter::parse_body(OBJECT_PROPERTY_FILTER, &body).unwrap(),
        open
    );
    assert!(open.matches(7));
    assert!(open.matches(u64::MAX));
    assert!(!open.matches(6));

    assert!(
        RangeFilter::new(
            1,
            None,
            vec![Range {
                start: 5,
                end: Some(4)
            }]
        )
        .is_err()
    );
    assert!(
        RangeFilter::new(
            1,
            None,
            vec![
                Range {
                    start: 5,
                    end: Some(10)
                },
                Range {
                    start: 7,
                    end: Some(8)
                }
            ]
        )
        .is_err()
    );
    assert!(
        RangeFilter::new(
            1,
            None,
            vec![
                Range {
                    start: 0,
                    end: None
                },
                Range {
                    start: 1,
                    end: Some(2)
                }
            ]
        )
        .is_err()
    );
    assert!(
        RangeFilter::new(
            1,
            Some(3),
            vec![Range {
                start: 0,
                end: Some(1)
            }]
        )
        .is_err()
    );

    assert_eq!(
        RangeFilter::parse_body(SUBGROUP_FILTER, &[]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        RangeFilter::parse_body(OBJECT_PROPERTY_FILTER, &[1]),
        Err(DecodeError::NeedMore)
    );
    assert_eq!(
        RangeFilter::parse_body(OBJECT_PROPERTY_FILTER, &[1, 3]),
        Err(DecodeError::Invalid)
    );
    let mut overflowing_start = vec![1, 1, 0];
    overflowing_start.extend(encoded(u64::MAX));
    assert_eq!(
        RangeFilter::parse_body(SUBGROUP_FILTER, &overflowing_start),
        Err(DecodeError::Invalid)
    );
    let mut overflowing_end = vec![1];
    overflowing_end.extend(encoded(u64::MAX));
    overflowing_end.push(1);
    assert_eq!(
        RangeFilter::parse_body(SUBGROUP_FILTER, &overflowing_end),
        Err(DecodeError::Invalid)
    );

    let subgroup = RangeFilter::new(
        1,
        None,
        vec![Range {
            start: 0,
            end: Some(10),
        }],
    )
    .unwrap();
    let priority = RangeFilter::new(
        1,
        None,
        vec![Range {
            start: 0,
            end: Some(255),
        }],
    )
    .unwrap();
    let object_property = RangeFilter::new(
        2,
        Some(0x40),
        vec![Range {
            start: 1,
            end: Some(2),
        }],
    )
    .unwrap();
    let valid = [
        (SUBGROUP_FILTER, subgroup.clone()),
        (PRIORITY_FILTER, priority.clone()),
        (OBJECT_PROPERTY_FILTER, object_property.clone()),
    ];
    assert_eq!(moqumoqu::params::validate_range_filters(&valid, 3), Ok(()));
    assert!(moqumoqu::params::validate_range_filters(&valid, 2).is_err());
    assert!(
        moqumoqu::params::validate_range_filters(
            &[
                (SUBGROUP_FILTER, subgroup.clone()),
                (SUBGROUP_FILTER, subgroup.clone()),
            ],
            10
        )
        .is_err()
    );
    assert!(
        moqumoqu::params::validate_range_filters(
            &[(moqumoqu::params::SWITCH_FROM, subgroup.clone())],
            10
        )
        .is_err()
    );
    assert!(
        moqumoqu::params::validate_range_filters(
            &[(
                OBJECT_PROPERTY_FILTER,
                RangeFilter::new(
                    1,
                    None,
                    vec![Range {
                        start: 0,
                        end: Some(1)
                    }]
                )
                .unwrap()
            ),],
            10
        )
        .is_err()
    );
    assert!(
        moqumoqu::params::validate_range_filters(
            &[(
                PRIORITY_FILTER,
                RangeFilter::new(
                    1,
                    None,
                    vec![Range {
                        start: 0,
                        end: Some(256)
                    }]
                )
                .unwrap()
            )],
            10
        )
        .is_err()
    );
}

#[test]
fn parameters_properties_timeouts_and_fill() {
    use moqumoqu::params::{
        self, AUTHORIZATION_TOKEN, Entry, FILL_PARAMETERS, FILL_TIMEOUT, FORWARD, GROUP_ORDER,
        INCLUDE_PROPERTIES, LARGEST_OBJECT, LOCATION_FILTER, OBJECT_DELIVERY_TIMEOUT,
        OBJECT_PROPERTY_FILTER, Range, RangeFilter, SUBGROUP_DELIVERY_TIMEOUT, SUBGROUP_FILTER,
        SUBSCRIBER_PRIORITY, SWITCH_FROM, TRACK_NAMESPACE_PREFIX, Value,
    };

    let fill_body = params::encode_fill_parameters(&[
        Entry {
            kind: FILL_TIMEOUT,
            value: Value::VarInt(1000),
        },
        Entry {
            kind: SUBSCRIBER_PRIORITY,
            value: Value::Uint8(7),
        },
        Entry {
            kind: GROUP_ORDER,
            value: Value::Uint8(1),
        },
    ])
    .unwrap();
    let token = moqumoqu::auth::Token::use_value(0x10, b"secret")
        .encode()
        .unwrap();
    let range_filter = RangeFilter::new(
        3,
        None,
        vec![Range {
            start: 1,
            end: Some(4),
        }],
    )
    .unwrap();
    let entries = vec![
        Entry {
            kind: OBJECT_DELIVERY_TIMEOUT,
            value: Value::VarInt(500),
        },
        Entry {
            kind: AUTHORIZATION_TOKEN,
            value: Value::Bytes(token),
        },
        Entry {
            kind: SUBGROUP_DELIVERY_TIMEOUT,
            value: Value::VarInt(250),
        },
        Entry {
            kind: LARGEST_OBJECT,
            value: Value::Location {
                group: 11,
                object: 2,
            },
        },
        Entry {
            kind: FORWARD,
            value: Value::Uint8(1),
        },
        Entry {
            kind: SUBSCRIBER_PRIORITY,
            value: Value::Uint8(9),
        },
        moqumoqu::control::location_filter_entry(moqumoqu::control::LocationFilter::NextObject)
            .unwrap(),
        Entry {
            kind: GROUP_ORDER,
            value: Value::Uint8(1),
        },
        Entry {
            kind: FILL_PARAMETERS,
            value: Value::Bytes(fill_body.clone()),
        },
        Entry {
            kind: SWITCH_FROM,
            value: Value::Bytes(b"old".to_vec()),
        },
        Entry {
            kind: SUBGROUP_FILTER,
            value: Value::RangeFilter(range_filter.clone()),
        },
        Entry {
            kind: TRACK_NAMESPACE_PREFIX,
            value: Value::Namespace(vec![b"ns".to_vec()]),
        },
        Entry {
            kind: INCLUDE_PROPERTIES,
            value: Value::Uint8(1),
        },
    ];
    let mut sorted = entries.clone();
    sorted.sort_by_key(|entry| entry.kind);
    let bytes = params::encode_parameters(&sorted).unwrap();
    let (parsed, used) = params::parse_parameters(&bytes, sorted.len() as u64).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(parsed, sorted);

    assert_eq!(
        params::parse_fill_parameters(&fill_body).unwrap(),
        vec![
            Entry {
                kind: FILL_TIMEOUT,
                value: Value::VarInt(1000)
            },
            Entry {
                kind: SUBSCRIBER_PRIORITY,
                value: Value::Uint8(7)
            },
            Entry {
                kind: GROUP_ORDER,
                value: Value::Uint8(1)
            }
        ]
    );

    // Empty range-filter bodies remove the filter.
    let empty = params::encode_parameters(&[Entry {
        kind: SUBGROUP_FILTER,
        value: Value::Empty,
    }])
    .unwrap();
    let (parsed, _) = params::parse_parameters(&empty, 1).unwrap();
    assert_eq!(parsed[0].value, Value::Empty);

    // SUBSCRIBE carries sorted timeout, filter, fill, property and auth params.
    let object_range = RangeFilter::new(
        1,
        Some(0x40),
        vec![Range {
            start: 2,
            end: Some(5),
        }],
    )
    .unwrap();
    let mut subscribe_params = moqumoqu::control::subscribe_parameters(
        moqumoqu::control::LocationFilter::AbsoluteRange {
            start_group: 3,
            start_object: 0,
            end_group: 9,
            end_object: 1,
        },
        &[(OBJECT_PROPERTY_FILTER, object_range.clone())],
        500,
        250,
        Some(&[Entry {
            kind: FILL_TIMEOUT,
            value: Value::VarInt(1000),
        }]),
    )
    .unwrap();
    subscribe_params.push(Entry {
        kind: AUTHORIZATION_TOKEN,
        value: Value::Bytes(
            moqumoqu::auth::Token::use_value(0x10, b"secret")
                .encode()
                .unwrap(),
        ),
    });
    let bytes = moqumoqu::control::encode_subscribe_with_parameters(
        6,
        &[b"ns"],
        b"video",
        &subscribe_params,
    )
    .unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SUBSCRIBE);
    let parsed = moqumoqu::control::parse_track_status(message.payload).unwrap();
    assert_eq!(parsed.request_id, 6);
    assert_eq!(parsed.namespace, vec![b"ns".to_vec()]);
    assert_eq!(parsed.track, b"video");
    assert!(
        parsed
            .parameters
            .windows(2)
            .all(|pair| pair[0].kind <= pair[1].kind)
    );
    assert_eq!(
        find(&parsed.parameters, OBJECT_DELIVERY_TIMEOUT).value,
        Value::VarInt(500)
    );
    assert_eq!(
        find(&parsed.parameters, SUBGROUP_DELIVERY_TIMEOUT).value,
        Value::VarInt(250)
    );
    assert_eq!(find(&parsed.parameters, FORWARD).value, Value::Uint8(1));
    assert_eq!(
        find(&parsed.parameters, SUBSCRIBER_PRIORITY).value,
        Value::Uint8(128)
    );
    assert_eq!(
        moqumoqu::control::location_filter_from_entry(find(&parsed.parameters, LOCATION_FILTER)),
        Some(moqumoqu::control::LocationFilter::AbsoluteRange {
            start_group: 3,
            start_object: 0,
            end_group: 9,
            end_object: 1,
        })
    );
    assert_eq!(
        find(&parsed.parameters, OBJECT_PROPERTY_FILTER),
        &Entry {
            kind: OBJECT_PROPERTY_FILTER,
            value: Value::RangeFilter(object_range),
        }
    );
    let fill = match &find(&parsed.parameters, FILL_PARAMETERS).value {
        Value::Bytes(bytes) => params::parse_fill_parameters(bytes).unwrap(),
        other => panic!("unexpected FILL_PARAMETERS value {other:?}"),
    };
    assert_eq!(fill[0].kind, FILL_TIMEOUT);
    let auth = match &find(&parsed.parameters, AUTHORIZATION_TOKEN).value {
        Value::Bytes(bytes) => moqumoqu::auth::Token::parse(bytes).unwrap().0,
        other => panic!("unexpected AUTHORIZATION_TOKEN value {other:?}"),
    };
    assert_eq!(auth, moqumoqu::auth::Token::use_value(0x10, b"secret"));
    assert_eq!(
        find(&parsed.parameters, INCLUDE_PROPERTIES).value,
        Value::Uint8(1)
    );

    // Track properties use parity alone, unlike message parameters.
    let properties = [
        Entry {
            kind: OBJECT_DELIVERY_TIMEOUT,
            value: Value::VarInt(500),
        },
        Entry {
            kind: SUBGROUP_DELIVERY_TIMEOUT,
            value: Value::VarInt(250),
        },
    ];
    let bytes =
        moqumoqu::control::encode_publish_with_properties(0, &[b"ns"], b"video", 3, &properties)
            .unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::PUBLISH);
    let publish = moqumoqu::control::parse_publish(message.payload).unwrap();
    assert_eq!(publish.request_id, 0);
    assert_eq!(publish.namespace, vec![b"ns".to_vec()]);
    assert_eq!(publish.track, b"video");
    assert_eq!(publish.track_alias, 3);
    assert_eq!(
        publish.parameters,
        [Entry {
            kind: FORWARD,
            value: Value::Uint8(1),
        }]
    );
    assert_eq!(publish.properties, properties);

    let encoded = params::encode_properties(&[
        Entry {
            kind: 0x10,
            value: Value::VarInt(123),
        },
        Entry {
            kind: 0x11,
            value: Value::Bytes(b"value".to_vec()),
        },
    ])
    .unwrap();
    let decoded = params::parse_properties(&encoded).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].value, Value::VarInt(123));
    assert_eq!(decoded[1].value, Value::Bytes(b"value".to_vec()));
}

#[test]
fn control_responses_and_state_messages() {
    use moqumoqu::params::{
        Entry, FORWARD, LARGEST_OBJECT, LOCATION_FILTER, OBJECT_DELIVERY_TIMEOUT,
        SUBSCRIBER_PRIORITY, Value,
    };

    let properties = [Entry {
        kind: OBJECT_DELIVERY_TIMEOUT,
        value: Value::VarInt(600),
    }];
    let bytes = moqumoqu::control::encode_subscribe_ok_with_largest_and_properties(
        42,
        Some((10, 3)),
        &properties,
    );
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SUBSCRIBE_OK);
    assert_eq!(
        moqumoqu::control::parse_subscribe_ok(message.payload).unwrap(),
        42
    );
    let ok = moqumoqu::control::parse_subscribe_ok_full(message.payload).unwrap();
    assert_eq!(ok.track_alias, 42);
    assert_eq!(
        ok.parameters,
        [Entry {
            kind: LARGEST_OBJECT,
            value: Value::Location {
                group: 10,
                object: 3
            }
        }]
    );
    assert_eq!(ok.properties, properties);

    let no_largest = moqumoqu::control::encode_subscribe_ok(1);
    let message = moqumoqu::control::parse_message(&no_largest).unwrap();
    let ok = moqumoqu::control::parse_subscribe_ok_full(message.payload).unwrap();
    assert_eq!(ok.track_alias, 1);
    assert!(ok.parameters.is_empty());

    let bytes = moqumoqu::control::encode_request_ok_largest_and_properties(
        Some((5, 1)),
        &[Entry {
            kind: 0x03,
            value: Value::Bytes(b"abc".to_vec()),
        }],
    );
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::REQUEST_OK);
    let ok = moqumoqu::control::parse_request_ok(message.payload).unwrap();
    assert_eq!(
        ok.parameters,
        [Entry {
            kind: LARGEST_OBJECT,
            value: Value::Location {
                group: 5,
                object: 1
            }
        }]
    );
    assert_eq!(
        ok.properties,
        [Entry {
            kind: 0x03,
            value: Value::Bytes(b"abc".to_vec()),
        }]
    );

    let bytes = moqumoqu::control::encode_track_status(8, &[b"ns"], b"video");
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::TRACK_STATUS);
    let status = moqumoqu::control::parse_track_status(message.payload).unwrap();
    assert_eq!(status.request_id, 8);
    assert_eq!(status.namespace, vec![b"ns".to_vec()]);
    assert_eq!(status.track, b"video");
    assert!(status.parameters.is_empty());

    let bytes = moqumoqu::control::encode_request_update_priority(4, 200);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::REQUEST_UPDATE);
    let update = moqumoqu::control::parse_request_update(message.payload).unwrap();
    assert_eq!(update.request_id, 4);
    assert_eq!(
        update.parameters,
        [Entry {
            kind: SUBSCRIBER_PRIORITY,
            value: Value::Uint8(200),
        }]
    );
    let bytes = moqumoqu::control::encode_request_update_forward(4, false);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let update = moqumoqu::control::parse_request_update(message.payload).unwrap();
    assert_eq!(
        update.parameters,
        [Entry {
            kind: FORWARD,
            value: Value::Uint8(0),
        }]
    );
    let bytes = moqumoqu::control::encode_request_update_with_parameters(
        4,
        &[
            Entry {
                kind: FORWARD,
                value: Value::Uint8(1),
            },
            Entry {
                kind: LARGEST_OBJECT,
                value: Value::Location {
                    group: 2,
                    object: 3,
                },
            },
        ],
    )
    .unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let update = moqumoqu::control::parse_request_update(message.payload).unwrap();
    assert_eq!(update.parameters.len(), 2);
    assert_eq!(update.parameters[0].kind, LARGEST_OBJECT);
    assert_eq!(update.parameters[1].kind, FORWARD);

    let bytes = moqumoqu::control::encode_fetch_ok(
        true,
        9,
        4,
        &[Entry {
            kind: LARGEST_OBJECT,
            value: Value::Location {
                group: 9,
                object: 4,
            },
        }],
        &properties,
    )
    .unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::FETCH_OK);
    let ok = moqumoqu::control::parse_fetch_ok(message.payload).unwrap();
    assert!(ok.end_of_track);
    assert_eq!(ok.end_group, 9);
    assert_eq!(ok.end_object, 4);
    assert_eq!(ok.parameters.len(), 1);
    assert_eq!(ok.properties, properties);
    let simple = moqumoqu::control::encode_fetch_ok_simple(0, 0);
    let message = moqumoqu::control::parse_message(&simple).unwrap();
    let ok = moqumoqu::control::parse_fetch_ok(message.payload).unwrap();
    assert!(!ok.end_of_track);
    assert_eq!((ok.end_group, ok.end_object), (0, 0));

    let bytes = moqumoqu::control::encode_publish_done(
        moqumoqu::control::publish_done_status::TRACK_ENDED,
        12,
        b"done",
    );
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::PUBLISH_DONE);
    let done = moqumoqu::control::parse_publish_done(message.payload).unwrap();
    assert_eq!(
        done.status_code,
        moqumoqu::control::publish_done_status::TRACK_ENDED
    );
    assert_eq!(done.stream_count, 12);
    assert_eq!(done.reason, "done");

    let bytes = moqumoqu::control::encode_goaway(Some(b"moqt://next"), 750);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::GOAWAY);
    let goaway = moqumoqu::control::parse_goaway(message.payload).unwrap();
    assert_eq!(goaway.new_session_uri.as_deref(), Some("moqt://next"));
    assert_eq!(goaway.timeout, 750);
    let bytes = moqumoqu::control::encode_goaway(None, 0);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    let goaway = moqumoqu::control::parse_goaway(message.payload).unwrap();
    assert_eq!(goaway.new_session_uri, None);
    assert_eq!(goaway.timeout, 0);

    let bytes = moqumoqu::control::encode_request_error(
        moqumoqu::control::request_error_code::TIMEOUT,
        250,
        b"timeout",
    );
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::REQUEST_ERROR);
    let error = moqumoqu::control::parse_request_error(message.payload).unwrap();
    assert_eq!(error.code, moqumoqu::control::request_error_code::TIMEOUT);
    assert_eq!(error.retry_interval, 250);
    assert_eq!(error.reason, "timeout");

    let state_parameters = [
        Entry {
            kind: LARGEST_OBJECT,
            value: Value::Location {
                group: 7,
                object: 2,
            },
        },
        Entry {
            kind: FORWARD,
            value: Value::Uint8(1),
        },
        moqumoqu::control::location_filter_entry(moqumoqu::control::LocationFilter::NextObject)
            .unwrap(),
    ];
    let bytes = moqumoqu::control::encode_publish_state_notify(&state_parameters).unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::PUBLISH_STATE_NOTIFY);
    let parsed = moqumoqu::control::parse_publish_state_notify(message.payload).unwrap();
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].kind, LARGEST_OBJECT);
    assert_eq!(parsed[1].kind, FORWARD);
    assert_eq!(parsed[2].kind, LOCATION_FILTER);
    assert_eq!(parsed.len(), 3);

    let bytes = moqumoqu::control::encode_publish_skipped(&[b"a", b"b"], b"video");
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::PUBLISH_SKIPPED);
    let skipped = moqumoqu::control::parse_publish_skipped(message.payload).unwrap();
    assert_eq!(skipped.namespace_suffix, vec![b"a".to_vec(), b"b".to_vec()]);
    assert_eq!(skipped.track, b"video");
}

#[test]
fn namespace_messages_and_requests() {
    use moqumoqu::params::{self, Entry, Range, RangeFilter, TRACK_PROPERTY_FILTER, Value};

    let bytes = moqumoqu::control::encode_publish_namespace(0, &[b"moq-test", b"interop"]);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::PUBLISH_NAMESPACE);
    let announce = moqumoqu::control::parse_publish_namespace(message.payload).unwrap();
    assert_eq!(announce.request_id, 0);
    assert_eq!(
        announce.namespace,
        vec![b"moq-test".to_vec(), b"interop".to_vec()]
    );
    assert!(announce.parameters.is_empty());

    let bytes = moqumoqu::control::encode_subscribe_namespace(0, &[b"moq-test"]);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SUBSCRIBE_NAMESPACE);
    let request = moqumoqu::control::parse_namespace_request(message.payload).unwrap();
    assert_eq!(request.request_id, 0);
    assert_eq!(request.namespace, vec![b"moq-test".to_vec()]);
    assert!(request.parameters.is_empty());

    let filter = RangeFilter::new(
        1,
        Some(0x40),
        vec![Range {
            start: 2,
            end: Some(9),
        }],
    )
    .unwrap();
    let bytes = moqumoqu::control::encode_subscribe_tracks_with_parameters(
        2,
        &[b"moq-test"],
        &[Entry {
            kind: TRACK_PROPERTY_FILTER,
            value: Value::RangeFilter(filter.clone()),
        }],
    )
    .unwrap();
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::SUBSCRIBE_TRACKS);
    let request = moqumoqu::control::parse_namespace_request(message.payload).unwrap();
    assert_eq!(request.request_id, 2);
    assert_eq!(request.namespace, vec![b"moq-test".to_vec()]);
    assert_eq!(
        request.parameters,
        [Entry {
            kind: TRACK_PROPERTY_FILTER,
            value: Value::RangeFilter(filter),
        }]
    );

    let bytes = moqumoqu::control::encode_namespace(&[b"child"]);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::NAMESPACE);
    let namespace = moqumoqu::control::parse_namespace(message.payload).unwrap();
    assert_eq!(namespace.suffix, vec![b"child".to_vec()]);
    assert!(namespace.parameters.is_empty());

    let bytes = moqumoqu::control::encode_namespace_done(&[b"gone"]);
    let message = moqumoqu::control::parse_message(&bytes).unwrap();
    assert_eq!(message.kind, moqumoqu::control::NAMESPACE_DONE);
    let namespace = moqumoqu::control::parse_namespace(message.payload).unwrap();
    assert_eq!(namespace.suffix, vec![b"gone".to_vec()]);

    let mut payload = Vec::new();
    moqumoqu::varint::put(&mut payload, 1);
    moqumoqu::varint::put(&mut payload, 5);
    payload.extend_from_slice(b"child");
    moqumoqu::varint::put(&mut payload, 1);
    let param_bytes = params::encode_parameters(&[Entry {
        kind: params::FORWARD,
        value: Value::Uint8(1),
    }])
    .unwrap();
    payload.extend_from_slice(&param_bytes);
    let namespace = moqumoqu::control::parse_namespace(&payload).unwrap();
    assert_eq!(namespace.suffix, vec![b"child".to_vec()]);
    assert_eq!(
        namespace.parameters,
        [Entry {
            kind: params::FORWARD,
            value: Value::Uint8(1),
        }]
    );
}

#[test]
fn subgroup_headers_flags_and_object_framing() {
    use moqumoqu::data::{
        self, PADDING_DATAGRAM_TYPE, PADDING_STREAM_TYPE, SubgroupIdMode, object_status,
    };

    let bytes = data::encode_subgroup_header(2, 7, 200, true);
    let (header, used) = data::parse_subgroup_header(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(header.track_alias, 2);
    assert_eq!(header.group_id, 7);
    assert_eq!(header.subgroup_id_mode, SubgroupIdMode::Zero);
    assert_eq!(header.publisher_priority, Some(200));
    assert!(!header.has_properties);
    assert!(header.end_of_group);
    assert!(header.first_object);
    assert_eq!(header.resolved_subgroup_id(99), 0);

    // Explicit mode, properties, end of group, explicit priority (kind 0x1D).
    let bytes = [0x1D, 2, 3, 5, 42];
    let (header, used) = data::parse_subgroup_header(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(header.subgroup_id_mode, SubgroupIdMode::Explicit);
    assert_eq!(header.subgroup_id, Some(5));
    assert_eq!(header.publisher_priority, Some(42));
    assert!(header.has_properties);
    assert!(header.end_of_group);
    assert!(!header.first_object);
    assert_eq!(header.resolved_subgroup_id(99), 5);
    let reencoded = data::encode_subgroup_header_for(&header, 9);
    let (parsed, _) = data::parse_subgroup_header(&reencoded).unwrap();
    assert_eq!(parsed.track_alias, 9);
    assert_eq!(parsed.group_id, 3);
    assert_eq!(parsed.subgroup_id_mode, SubgroupIdMode::Explicit);
    assert_eq!(parsed.subgroup_id, Some(5));
    assert_eq!(parsed.publisher_priority, Some(42));
    assert!(parsed.has_properties);
    assert!(parsed.end_of_group);

    // First-object mode with default priority (kind 0x32).
    let bytes = [0x32, 1, 2];
    let (header, _) = data::parse_subgroup_header(&bytes).unwrap();
    assert_eq!(header.subgroup_id_mode, SubgroupIdMode::FirstObject);
    assert_eq!(header.subgroup_id, None);
    assert_eq!(header.publisher_priority, None);
    assert_eq!(header.resolved_subgroup_id(77), 77);
    let reencoded = data::encode_subgroup_header_for(&header, 4);
    let (parsed, _) = data::parse_subgroup_header(&reencoded).unwrap();
    assert_eq!(parsed.track_alias, 4);
    assert_eq!(parsed.subgroup_id_mode, SubgroupIdMode::FirstObject);
    assert_eq!(parsed.publisher_priority, None);

    let bytes = data::encode_subgroup_header_with_properties(2, 7, 128, false, true);
    let (header, _) = data::parse_subgroup_header(&bytes).unwrap();
    assert!(header.has_properties);
    assert!(!header.end_of_group);
    assert_eq!(header.publisher_priority, Some(128));
    assert_eq!(header.subgroup_id_mode, SubgroupIdMode::Zero);

    let padding = data::encode_padding_stream(4);
    let (kind, used) = moqumoqu::varint::get(&padding).unwrap();
    assert_eq!(kind, PADDING_STREAM_TYPE);
    assert_eq!(padding.len() - used, 4);
    assert_eq!(&padding[used..], &[0, 0, 0, 0]);
    assert!(data::is_padding_stream(kind));
    assert!(!data::is_padding_stream(0x10));
    let padding = data::encode_padding_datagram(3);
    assert_eq!(
        moqumoqu::varint::get(&padding).unwrap(),
        (PADDING_DATAGRAM_TYPE, padding.len() - 3)
    );
    assert!(data::is_padding_datagram(&padding));
    assert!(!data::is_padding_datagram(&data::encode_object(0, b"")));

    let first = data::encode_object(5, b"hello");
    let (object, used) = data::parse_object(&first, None, false).unwrap();
    assert_eq!(used, first.len());
    assert_eq!(object.object_id, 5);
    assert_eq!(object.payload, Some(b"hello".as_slice()));
    assert!(object.properties.is_empty());
    assert_eq!(object.status, None);

    let second = data::encode_object(0, b"x");
    let (object, used) = data::parse_object(&second, Some(5), false).unwrap();
    assert_eq!(used, second.len());
    assert_eq!(object.object_id, 6);
    assert_eq!(object.payload, Some(b"x".as_slice()));

    let properties = data::encode_loc_timestamp(123_456);
    let with_props = data::encode_object_with_properties(0, &properties, b"frame");
    let header = data::parse_object_header(&with_props, Some(6), true).unwrap();
    assert_eq!(header.object_id, 7);
    assert_eq!(header.payload_len, Some(5));
    assert_eq!(header.header_len, with_props.len() - 5);
    let (object, used) = data::parse_object(&with_props, Some(6), true).unwrap();
    assert_eq!(used, with_props.len());
    assert_eq!(object.object_id, 7);
    assert_eq!(object.payload, Some(b"frame".as_slice()));
    assert_eq!(object.properties.len(), 1);
    assert_eq!(object.properties[0].kind, 0x10);
    assert_eq!(
        object.properties[0].value,
        moqumoqu::params::Value::VarInt(123_456)
    );

    for (status, expected) in [
        (0u64, object_status::NORMAL),
        (3, object_status::END_OF_GROUP),
        (4, object_status::END_OF_TRACK),
    ] {
        assert_eq!(status, expected);
        let mut bytes = Vec::new();
        moqumoqu::varint::put(&mut bytes, 0);
        moqumoqu::varint::put(&mut bytes, 0);
        moqumoqu::varint::put(&mut bytes, status);
        let (object, used) = data::parse_object(&bytes, None, false).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(object.payload, None);
        assert_eq!(object.status, Some(status));
    }
}

#[test]
fn datagram_flags_fields_and_status() {
    use moqumoqu::datagram::{encode_datagram, encode_datagram_with_properties, parse_datagram};

    let bytes = encode_datagram(3, 4, 0, Some(200), true, b"frame");
    let (datagram, used) = parse_datagram(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(datagram.track_alias, 3);
    assert_eq!(datagram.group_id, 4);
    assert_eq!(datagram.object_id, 0);
    assert_eq!(datagram.publisher_priority, Some(200));
    assert!(datagram.end_of_group);
    assert_eq!(datagram.payload, Some(b"frame".as_slice()));
    assert_eq!(datagram.status, None);

    let bytes = encode_datagram(3, 4, 5, None, false, b"x");
    let (datagram, _) = parse_datagram(&bytes).unwrap();
    assert_eq!(datagram.object_id, 5);
    assert_eq!(datagram.publisher_priority, None);
    assert!(!datagram.end_of_group);
    assert_eq!(datagram.payload, Some(b"x".as_slice()));

    let properties = moqumoqu::data::encode_loc_timestamp(42);
    let bytes = encode_datagram_with_properties(2, 9, 1, Some(128), false, &properties, b"p");
    let (datagram, used) = parse_datagram(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(datagram.object_id, 1);
    assert_eq!(datagram.properties.len(), 1);
    assert_eq!(datagram.properties[0].kind, 0x10);
    assert_eq!(
        datagram.properties[0].value,
        moqumoqu::params::Value::VarInt(42)
    );
    assert_eq!(datagram.payload, Some(b"p".as_slice()));

    // Status-only datagram: Status | Zero Object ID | Default Priority.
    let mut bytes = Vec::new();
    moqumoqu::varint::put(&mut bytes, 0x2C);
    moqumoqu::varint::put(&mut bytes, 3);
    moqumoqu::varint::put(&mut bytes, 4);
    moqumoqu::varint::put(&mut bytes, moqumoqu::data::object_status::END_OF_GROUP);
    let (datagram, used) = parse_datagram(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(datagram.track_alias, 3);
    assert_eq!(datagram.group_id, 4);
    assert_eq!(datagram.object_id, 0);
    assert_eq!(datagram.publisher_priority, None);
    assert_eq!(
        datagram.status,
        Some(moqumoqu::data::object_status::END_OF_GROUP)
    );
    assert_eq!(datagram.payload, None);

    // Normal status keeps properties; Status | Zero | Default | Properties.
    let mut bytes = Vec::new();
    moqumoqu::varint::put(&mut bytes, 0x2D);
    moqumoqu::varint::put(&mut bytes, 2);
    moqumoqu::varint::put(&mut bytes, 3);
    moqumoqu::varint::put(&mut bytes, properties.len() as u64);
    bytes.extend_from_slice(&properties);
    moqumoqu::varint::put(&mut bytes, 0);
    let (datagram, used) = parse_datagram(&bytes).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(datagram.status, Some(0));
    assert_eq!(datagram.payload, None);
    assert_eq!(datagram.properties.len(), 1);
    assert_eq!(
        datagram.properties[0].value,
        moqumoqu::params::Value::VarInt(42)
    );
}

#[test]
fn fetch_headers_objects_descending_and_range_markers() {
    use moqumoqu::fetch::{
        FetchContext, FetchObject, FetchObjectInput, encode_fetch_header, encode_fetch_object,
        parse_fetch_header, parse_fetch_object, parse_fetch_object_with_order,
    };

    let bytes = encode_fetch_header(6);
    let (header, used) = parse_fetch_header(&bytes).unwrap();
    assert_eq!(header.request_id, 6);
    assert_eq!(used, bytes.len());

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
            assert_eq!((group_id, object_id), (10, 0));
            assert_eq!(subgroup_id, None);
            assert_eq!(publisher_priority, 200);
            assert!(properties.is_empty());
            assert_eq!(payload, b"a");
            assert!(datagram);
        }
        other => panic!("unexpected fetch object {other:?}"),
    }

    let same_group = FetchObjectInput {
        group_id: 10,
        object_id: 1,
        subgroup_id: None,
        publisher_priority: 200,
        properties: &[],
        payload: b"b",
        datagram: true,
    };
    let (bytes, next_context) = encode_fetch_object(same_group, Some(&context), false).unwrap();
    let (object, parsed_context, _) = parse_fetch_object(&bytes, Some(&parsed_context)).unwrap();
    assert_eq!(parsed_context, next_context);
    assert!(matches!(
        object,
        FetchObject::Object {
            group_id: 10,
            object_id: 1,
            datagram: true,
            payload: b"b",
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
    let (bytes, _) = encode_fetch_object(next_group, Some(&next_context), false).unwrap();
    let (object, _, _) = parse_fetch_object(&bytes, Some(&parsed_context)).unwrap();
    assert!(matches!(
        object,
        FetchObject::Object {
            group_id: 11,
            object_id: 0,
            ..
        }
    ));

    let properties = moqumoqu::params::encode_properties(&[moqumoqu::params::Entry {
        kind: 0x10,
        value: moqumoqu::params::Value::VarInt(42),
    }])
    .unwrap();
    let explicit = FetchObjectInput {
        group_id: 3,
        object_id: 2,
        subgroup_id: Some(7),
        publisher_priority: 42,
        properties: &properties,
        payload: b"p",
        datagram: false,
    };
    let (bytes, context) = encode_fetch_object(explicit, None, false).unwrap();
    assert_eq!(context.subgroup_id, Some(0));
    let (object, parsed_context, used) = parse_fetch_object(&bytes, None).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(parsed_context.subgroup_id, Some(7));
    match object {
        FetchObject::Object {
            subgroup_id,
            properties: parsed,
            datagram,
            payload,
            ..
        } => {
            assert_eq!(subgroup_id, Some(7));
            assert_eq!(parsed, properties);
            assert!(!datagram);
            assert_eq!(payload, b"p");
        }
        other => panic!("unexpected fetch object {other:?}"),
    }

    let context = FetchContext {
        group_id: 10,
        subgroup_id: None,
        object_id: 0,
        publisher_priority: Some(200),
    };
    let descending = FetchObjectInput {
        group_id: 8,
        object_id: 0,
        subgroup_id: None,
        publisher_priority: 200,
        properties: &[],
        payload: b"d",
        datagram: true,
    };
    let (bytes, _) = encode_fetch_object(descending, Some(&context), true).unwrap();
    let (object, parsed_context, _) =
        parse_fetch_object_with_order(&bytes, Some(&context), true).unwrap();
    assert_eq!(parsed_context.group_id, 8);
    assert!(matches!(
        object,
        FetchObject::Object {
            group_id: 8,
            object_id: 0,
            ..
        }
    ));

    for marker in [0x8C_u64, 0x10C, 0x20C] {
        let mut bytes = Vec::new();
        moqumoqu::varint::put(&mut bytes, marker);
        moqumoqu::varint::put(&mut bytes, 4);
        moqumoqu::varint::put(&mut bytes, 2);
        let (object, context, used) = parse_fetch_object(&bytes, None).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(context.group_id, 4);
        assert_eq!(context.object_id, 2);
        assert!(matches!(
            object,
            FetchObject::EndOfRange {
                kind,
                group_id: 4,
                object_id: 2,
            } if kind == marker
        ));
    }
}

#[test]
fn auth_tokens_alias_types_and_cache() {
    use moqumoqu::auth::{AuthError, Token, TokenCache, alias_type};

    for token in [
        Token::delete(5),
        Token::register(2, 0x10, b"secret"),
        Token::use_alias(2),
        Token::use_value(0x10, b"secret"),
    ] {
        let bytes = token.encode().unwrap();
        let (parsed, used) = Token::parse(&bytes).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(parsed, token);
    }
    assert_eq!(alias_type::DELETE, 0);
    assert_eq!(alias_type::REGISTER, 1);
    assert_eq!(alias_type::USE_ALIAS, 2);
    assert_eq!(alias_type::USE_VALUE, 3);

    let mut cache = TokenCache::new(64);
    cache.register(1, 0x10, b"abc").unwrap();
    assert_eq!(
        cache.register(1, 0x10, b"other"),
        Err(AuthError::DuplicateAlias)
    );
    assert_eq!(cache.use_alias(1), Ok((0x10, b"abc".as_slice())));
    assert_eq!(
        cache.resolve(&Token::use_alias(1)),
        Ok(Some((0x10, b"abc".to_vec())))
    );
    assert_eq!(cache.resolve(&Token::delete(1)), Ok(None));
    assert_eq!(cache.use_alias(1), Err(AuthError::UnknownAlias));
    assert_eq!(
        cache.resolve(&Token::delete(1)),
        Err(AuthError::UnknownAlias)
    );
    assert_eq!(
        cache.resolve(&Token::use_value(0x20, b"raw")),
        Ok(Some((0x20, b"raw".to_vec())))
    );
    cache.register(2, 0x10, b"new").unwrap();

    let mut small = TokenCache::new(20);
    small.register(1, 0x10, b"abcd").unwrap();
    assert_eq!(
        small.register(2, 0x10, b"x").unwrap_err(),
        AuthError::CacheFull
    );
    small.delete(1).unwrap();
    small.register(2, 0x10, b"x").unwrap();

    let mut none = TokenCache::new(0);
    assert_eq!(
        none.register(1, 0x10, b"x").unwrap_err(),
        AuthError::CacheFull
    );
    assert_eq!(
        none.resolve(&Token::use_value(0x10, b"raw")),
        Ok(Some((0x10, b"raw".to_vec())))
    );
}

#[test]
fn draft_parameter_codes_and_error_constants() {
    use moqumoqu::control::request_error_code;
    use moqumoqu::params::*;

    assert_eq!(OBJECT_DELIVERY_TIMEOUT, 0x02);
    assert_eq!(AUTHORIZATION_TOKEN, 0x03);
    assert_eq!(RENDEZVOUS_TIMEOUT, 0x04);
    assert_eq!(SUBGROUP_DELIVERY_TIMEOUT, 0x06);
    assert_eq!(LARGEST_OBJECT, 0x09);
    assert_eq!(FILL_TIMEOUT, 0x0A);
    assert_eq!(FORWARD, 0x10);
    assert_eq!(SUBSCRIBER_PRIORITY, 0x20);
    assert_eq!(LOCATION_FILTER, 0x21);
    assert_eq!(GROUP_ORDER, 0x22);
    assert_eq!(FILL_PARAMETERS, 0x23);
    assert_eq!(SWITCH_FROM, 0x24);
    assert_eq!(SUBGROUP_FILTER, 0x25);
    assert_eq!(OBJECT_ID_FILTER, 0x26);
    assert_eq!(PRIORITY_FILTER, 0x27);
    assert_eq!(OBJECT_PROPERTY_FILTER, 0x28);
    assert_eq!(TRACK_PROPERTY_FILTER, 0x29);
    assert_eq!(TRACK_NAMESPACE_PREFIX, 0x34);
    assert_eq!(INCLUDE_PROPERTIES, 0x35);

    assert_eq!(request_error_code::INTERNAL_ERROR, 0x0);
    assert_eq!(request_error_code::UNAUTHORIZED, 0x1);
    assert_eq!(request_error_code::TIMEOUT, 0x2);
    assert_eq!(request_error_code::NOT_SUPPORTED, 0x3);
    assert_eq!(request_error_code::EXPIRED_AUTH_TOKEN, 0x5);
    assert_eq!(request_error_code::GOING_AWAY, 0x6);
    assert_eq!(request_error_code::MALFORMED_TRACK, 0x12);
    assert_eq!(request_error_code::INVALID_FILTER, 0x36);
}
