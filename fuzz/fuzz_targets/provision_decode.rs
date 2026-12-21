#![no_main]

use libfuzzer_sys::fuzz_target;
use moqumoqu_provision::{
    CONFIG_SCHEMA_VERSION, StoredConfigBlobs, decode_stored_config, encode_stored_config,
};

fuzz_target!(|input: &[u8]| {
    // Split the input into 14 one-byte length-prefixed NVS blobs.
    let mut parts = [None::<&[u8]>; 14];
    let mut offset = 0usize;
    for part in &mut parts {
        let Some(&length) = input.get(offset) else {
            break;
        };
        offset += 1;
        let end = offset.saturating_add(usize::from(length));
        if end > input.len() {
            break;
        }
        *part = Some(&input[offset..end]);
        offset = end;
    }
    let decoded = decode_stored_config(StoredConfigBlobs {
        ready: parts[0],
        version: parts[1],
        ssid: parts[2],
        password: parts[3],
        relay: parts[4],
        cert: parts[5],
        delivery_mode: parts[6],
        audio_only: parts[7],
        video_filter: parts[8],
        video_start_group: parts[9],
        video_start_object: parts[10],
        video_end_group: parts[11],
        video_end_object: parts[12],
        auth_token: parts[13],
    });
    if let Ok(Some(config)) = decoded {
        assert!(config.validate().is_ok());
        let encoded = encode_stored_config(&config).expect("decoded config re-encodes");
        assert_eq!(encoded.version, vec![CONFIG_SCHEMA_VERSION]);
        assert_eq!(encoded.blobs().len(), 13);
    }
});
