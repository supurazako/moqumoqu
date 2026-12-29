#![no_main]

#![allow(dead_code)]
#[path = "../../crates/relay/src/policy.rs"]
mod policy;

use libfuzzer_sys::fuzz_target;
use policy::{AuthPolicy, Operation};

fuzz_target!(|input: &[u8]| {
    let text = String::from_utf8_lossy(input);
    let Ok(parsed) = AuthPolicy::parse(&text) else {
        return;
    };
    assert!(parsed.rule_count() <= 128);

    let token = &input[..input.len().min(256)];
    let _ = parsed.authorize(
        token,
        Operation::Publish,
        &[token.to_vec()],
        Some(token),
    );
    let _ = parsed.authorize(b"", Operation::Subscribe, &[], None);

    // Parsing is deterministic and identical rules compare equal.
    let identical = AuthPolicy::parse(&text).expect("same policy text parses");
    assert!(parsed.same_token_rule(&identical, token));
    assert!(parsed.same_token_rule(&identical, b"definitely-missing-token"));
});
