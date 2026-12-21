#![no_main]

use libfuzzer_sys::fuzz_target;
use moqumoqu::{auth, control, data, datagram, fetch, fetch::FetchContext, params, varint};

fuzz_target!(|input: &[u8]| {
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
    let _ = auth::bearer_parameter(input);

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
});
