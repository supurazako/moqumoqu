#![no_main]

use libfuzzer_sys::fuzz_target;
use moqumoqu_provision::{ProvisionEvent, Provisioner, encode_stored_config};

fuzz_target!(|input: &[u8]| {
    let text = String::from_utf8_lossy(input);
    let mut provisioner = Provisioner::new();
    for line in text.lines().take(256) {
        match provisioner.handle_line(line) {
            Ok(Some(ProvisionEvent::Committed(config))) => {
                assert!(config.validate().is_ok());
                let encoded = encode_stored_config(&config).expect("valid config encodes");
                assert_eq!(encoded.version, vec![moqumoqu_provision::CONFIG_SCHEMA_VERSION]);
                assert_eq!(encoded.blobs().len(), 13);
            }
            Ok(_) => {}
            Err(_) => {}
        }
        let _ = provisioner.handle_line("status");
    }
});
