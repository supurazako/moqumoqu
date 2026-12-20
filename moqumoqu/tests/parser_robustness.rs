//! Deterministic parser robustness testing without external fuzz crates.
//!
//! Every parser is exposed to valid encodings, all of their prefixes, seeded
//! mutations, and pseudo-random byte streams. The test requires every call to
//! return a `DecodeResult` (never panic) and never report consuming more bytes
//! than were supplied.

use moqumoqu::{auth, control, data, datagram, fetch, fetch::FetchContext, params, varint};

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 24) as u8
    }

    fn below(&mut self, limit: usize) -> usize {
        if limit == 0 {
            0
        } else {
            ((self.next_u64() >> 32) as usize) % limit
        }
    }
}

fn check_parsers(input: &[u8]) {
    if let Ok((_, used)) = varint::get(input) {
        assert!(used <= input.len());
    }

    if let Ok(message) = control::parse_message(input) {
        assert!(message.consumed <= input.len());
    }
    let _ = control::parse_setup_options(input);
    if let Ok((_, used)) = control::parse_location_filter(input) {
        assert!(used <= input.len());
    }
    let _ = control::parse_subscribe_ok(input);
    let _ = control::parse_subscribe_ok_full(input);
    let _ = control::parse_request_ok(input);
    let _ = control::parse_goaway(input);
    let _ = control::parse_request_error(input);
    let _ = control::parse_publish_done(input);
    let _ = control::parse_publish_state_notify(input);
    let _ = control::parse_publish_skipped(input);
    let _ = control::parse_namespace_request(input);
    let _ = control::parse_publish_namespace(input);
    let _ = control::parse_publish(input);
    let _ = control::parse_track_status(input);
    let _ = control::parse_request_update(input);
    let _ = control::parse_fetch(input);
    let _ = control::parse_fetch_ok(input);
    let _ = control::parse_namespace(input);

    let mut counts = vec![0u64, 1, 2, 4, 8, 16];
    if let Ok((count, _)) = varint::get(input) {
        counts.push(count);
    }
    for count in counts {
        if let Ok((_, used)) = params::parse_parameters(input, count) {
            assert!(used <= input.len());
        }
    }
    let _ = params::parse_properties(input);
    let _ = params::parse_fill_parameters(input);
    for kind in 0x25..=0x29 {
        if let Ok(filter) = params::RangeFilter::parse_body(kind, input) {
            let encoded = filter.encode_body().expect("parsed filter re-encodes");
            let reparsed =
                params::RangeFilter::parse_body(kind, &encoded).expect("re-encoded filter parses");
            assert_eq!(reparsed, filter);
        }
    }

    let _ = auth::Token::parse(input);

    if let Ok((_, used)) = data::parse_subgroup_header(input) {
        assert!(used <= input.len());
    }
    let _ = data::is_padding_datagram(input);
    for previous in [None, Some(7), Some(u64::MAX)] {
        for has_properties in [false, true] {
            if let Ok(header) = data::parse_object_header(input, previous, has_properties) {
                assert!(header.header_len <= input.len());
            }
            if let Ok((_, used)) = data::parse_object(input, previous, has_properties) {
                assert!(used <= input.len());
            }
        }
    }

    if let Ok((object, used)) = datagram::parse_datagram(input) {
        assert!(used <= input.len());
        if object.payload.is_some() {
            assert_eq!(used, input.len());
        }
    }

    if let Ok((_, used)) = fetch::parse_fetch_header(input) {
        assert!(used <= input.len());
    }
    let contexts = [
        None,
        Some(FetchContext {
            group_id: 10,
            subgroup_id: None,
            object_id: 4,
            publisher_priority: Some(128),
        }),
        Some(FetchContext {
            group_id: 10,
            subgroup_id: Some(1),
            object_id: 4,
            publisher_priority: Some(128),
        }),
    ];
    for previous in &contexts {
        if let Ok((_, _, used)) = fetch::parse_fetch_object(input, previous.as_ref()) {
            assert!(used <= input.len());
        }
        if let Ok((_, _, used)) =
            fetch::parse_fetch_object_with_order(input, previous.as_ref(), true)
        {
            assert!(used <= input.len());
        }
    }
}

fn check_input(input: &[u8]) {
    let result = std::panic::catch_unwind(|| check_parsers(input));
    if result.is_err() {
        panic!("parser panicked on input: {input:02x?}");
    }
}

fn valid_corpus() -> Vec<Vec<u8>> {
    use params::{Entry, Range, RangeFilter, Value};

    let range_filter = RangeFilter::new(
        1,
        None,
        vec![
            Range {
                start: 2,
                end: Some(5),
            },
            Range {
                start: 10,
                end: None,
            },
        ],
    )
    .unwrap();
    let property_filter = RangeFilter::new(
        2,
        Some(0x40),
        vec![Range {
            start: 1,
            end: Some(9),
        }],
    )
    .unwrap();
    let properties = [Entry {
        kind: 0x02,
        value: Value::VarInt(500),
    }];
    let token = auth::Token::register(1, 0x10, b"secret").encode().unwrap();
    let fill = params::encode_fill_parameters(&[Entry {
        kind: params::FILL_TIMEOUT,
        value: Value::VarInt(100),
    }])
    .unwrap();
    let subscribe_params = control::subscribe_parameters(
        control::LocationFilter::AbsoluteRange {
            start_group: 3,
            start_object: 0,
            end_group: 9,
            end_object: 4,
        },
        &[(params::SUBGROUP_FILTER, range_filter.clone())],
        500,
        250,
        Some(&[Entry {
            kind: params::FILL_TIMEOUT,
            value: Value::VarInt(100),
        }]),
    )
    .unwrap();

    let mut corpus: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![0x00],
        vec![0x7F],
        vec![0x80, 0x80],
        vec![0xAF, 0x00],
        vec![0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
        control::encode_setup(b"/", b"localhost:14434"),
        control::encode_setup_with_options(b"/", b"relay:14434", 32, 4),
        control::encode_server_setup_with_limits(1024, 32, 4),
        control::encode_subscribe(0, &[b"moq-test"], b"video"),
        control::encode_subscribe_with_filter(
            2,
            &[b"moq-test", b"space"],
            b"track",
            control::LocationFilter::AbsoluteStartGroupEnd {
                start_group: 5,
                start_object: 1,
                end_group: 8,
            },
        )
        .unwrap(),
        control::encode_subscribe_with_options(
            4,
            &[b"ns"],
            b"track",
            control::LocationFilter::NextObject,
            &[(params::PRIORITY_FILTER, range_filter.clone())],
            100,
            200,
        )
        .unwrap(),
        control::encode_subscribe_with_fill(
            6,
            &[b"ns"],
            b"track",
            control::LocationFilter::None,
            &[Entry {
                kind: params::FILL_TIMEOUT,
                value: Value::VarInt(50),
            }],
        )
        .unwrap(),
        control::encode_subscribe_with_rendezvous_timeout(8, &[b"ns"], b"track", 500),
        control::encode_subscribe_with_parameters(10, &[b"ns"], b"track", &subscribe_params)
            .unwrap(),
        control::encode_publish_namespace(0, &[b"moq-test", b"interop"]),
        control::encode_subscribe_namespace(0, &[b"moq-test"]),
        control::encode_subscribe_tracks_with_parameters(
            2,
            &[b"moq-test"],
            &[Entry {
                kind: params::TRACK_PROPERTY_FILTER,
                value: Value::RangeFilter(property_filter.clone()),
            }],
        )
        .unwrap(),
        control::encode_subscribe_ok_with_largest_and_properties(7, Some((10, 2)), &properties),
        control::encode_request_ok_largest_and_properties(Some((10, 2)), &properties),
        control::encode_publish_with_properties(0, &[b"ns"], b"track", 3, &properties).unwrap(),
        control::encode_track_status(4, &[b"ns"], b"track"),
        control::encode_request_update_priority(2, 200),
        control::encode_request_update_forward(4, true),
        control::encode_request_update_with_parameters(
            6,
            &[
                Entry {
                    kind: params::FORWARD,
                    value: Value::Uint8(1),
                },
                Entry {
                    kind: params::LARGEST_OBJECT,
                    value: Value::Location {
                        group: 1,
                        object: 2,
                    },
                },
            ],
        )
        .unwrap(),
        control::encode_fetch_group(2, &[b"ns"], b"track", 7).unwrap(),
        control::encode_fetch_range(4, &[b"ns"], b"track", 3, 4, 10, 2).unwrap(),
        control::encode_fetch_ok(true, 9, 4, &properties[..0], &properties).unwrap(),
        control::encode_goaway(Some(b"moqt://next"), 500),
        control::encode_goaway(None, 0),
        control::encode_request_error(0x02, 250, b"timeout"),
        control::encode_publish_done(2, 12, b"done"),
        control::encode_publish_state_notify(&[
            Entry {
                kind: params::LARGEST_OBJECT,
                value: Value::Location {
                    group: 3,
                    object: 4,
                },
            },
            Entry {
                kind: params::FORWARD,
                value: Value::Uint8(1),
            },
            control::location_filter_entry(control::LocationFilter::NextObject).unwrap(),
        ])
        .unwrap(),
        control::encode_publish_skipped(&[b"ns", b"suffix"], b"track"),
        control::encode_namespace(&[b"child"]),
        control::encode_namespace_done(&[b"child"]),
        fetch::encode_fetch_header(6),
        data::encode_subgroup_header_with_properties(2, 7, 200, true, true),
        data::encode_padding_stream(4),
        data::encode_padding_datagram(3),
        datagram::encode_datagram(3, 4, 0, Some(200), true, b"frame"),
        datagram::encode_datagram_with_properties(
            3,
            4,
            1,
            None,
            false,
            &data::encode_loc_timestamp(42),
            b"frame",
        ),
        token,
        fill,
        range_filter.encode_body().unwrap(),
        property_filter.encode_body().unwrap(),
        params::encode_parameters(&[Entry {
            kind: params::LARGEST_OBJECT,
            value: Value::Location {
                group: 1,
                object: 2,
            },
        }])
        .unwrap(),
        params::encode_properties(&properties).unwrap(),
    ];

    let mut fetch_bytes = fetch::encode_fetch_header(4);
    let first = fetch::FetchObjectInput {
        group_id: 10,
        object_id: 1,
        subgroup_id: Some(2),
        publisher_priority: 200,
        properties: &data::encode_loc_timestamp(42),
        payload: b"a",
        datagram: false,
    };
    let (encoded, context) = fetch::encode_fetch_object(first, None, false).unwrap();
    fetch_bytes.extend_from_slice(&encoded);
    let second = fetch::FetchObjectInput {
        group_id: 11,
        object_id: 0,
        subgroup_id: None,
        publisher_priority: 128,
        properties: &[],
        payload: b"b",
        datagram: true,
    };
    let (encoded, _) = fetch::encode_fetch_object(second, Some(&context), false).unwrap();
    fetch_bytes.extend_from_slice(&encoded);
    corpus.push(fetch_bytes);

    let mut stream = data::encode_subgroup_header_with_properties(2, 7, 200, true, true);
    stream.extend_from_slice(&data::encode_object_with_properties(
        0,
        &data::encode_loc_timestamp(123),
        b"frame",
    ));
    stream.extend_from_slice(&data::encode_object(0, b"next"));
    stream.extend_from_slice(&[0, 0, 3]);
    corpus.push(stream);

    let mut status_datagram = Vec::new();
    varint::put(&mut status_datagram, 0x2C);
    varint::put(&mut status_datagram, 3);
    varint::put(&mut status_datagram, 4);
    varint::put(&mut status_datagram, data::object_status::END_OF_TRACK);
    corpus.push(status_datagram);

    let payloads: Vec<Vec<u8>> = corpus
        .iter()
        .filter_map(|bytes| {
            control::parse_message(bytes)
                .ok()
                .filter(|message| !message.payload.is_empty())
                .map(|message| message.payload.to_vec())
        })
        .collect();
    corpus.extend(payloads);

    corpus
}

#[test]
fn encoders_and_all_prefixes_decode_without_panicking() {
    let corpus = valid_corpus();
    for seed in &corpus {
        check_input(seed);
        for prefix in 0..seed.len() {
            check_input(&seed[..prefix]);
        }
    }
}

#[test]
fn seeded_mutations_of_valid_messages_do_not_panic() {
    let corpus = valid_corpus();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for seed in &corpus {
        for _ in 0..24 {
            let mut mutated = seed.clone();
            match rng.below(5) {
                0 => {
                    if !mutated.is_empty() {
                        let index = rng.below(mutated.len());
                        mutated[index] = rng.byte();
                    }
                }
                1 => {
                    if !mutated.is_empty() {
                        let index = rng.below(mutated.len());
                        mutated.truncate(index);
                    }
                }
                2 => {
                    let index = rng.below(mutated.len() + 1);
                    mutated.insert(index, rng.byte());
                }
                3 => {
                    if !mutated.is_empty() {
                        let index = rng.below(mutated.len());
                        mutated.remove(index);
                    }
                }
                _ => {
                    for _ in 0..=rng.below(4) {
                        if !mutated.is_empty() {
                            let index = rng.below(mutated.len());
                            mutated[index] ^= 1 << rng.below(8);
                        }
                    }
                }
            }
            check_input(&mutated);
        }
    }
}

#[test]
fn arbitrary_random_buffers_do_not_panic() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for _ in 0..512 {
        let length = rng.below(257);
        let mut buffer = Vec::with_capacity(length);
        for _ in 0..length {
            buffer.push(rng.byte());
        }
        check_input(&buffer);
    }

    // Length prefixes near integer boundaries, the most common panic source.
    let boundaries = [
        0u64,
        1,
        0x7F,
        0x80,
        0x3FFF,
        0x4000,
        0xFFFF,
        0x1_0000,
        u64::from(u32::MAX),
        u64::from(u32::MAX) + 1,
        u64::MAX - 1,
        u64::MAX,
    ];
    for winner in boundaries {
        let mut buffer = Vec::new();
        varint::put(&mut buffer, winner);
        buffer.extend_from_slice(&[0x03, 0x01, 0x02, 0x03]);
        check_input(&buffer);
        for prefix in 0..buffer.len() {
            check_input(&buffer[..prefix]);
        }
    }
}
