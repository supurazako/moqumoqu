//! Tests for the feature-gated development security profile.
#![cfg(feature = "insecure-dev")]

use std::{sync::Arc, time::Duration};

use moqumoqu_client::{
    ClientProfile,
    tls::{InsecureDevVerifier, tls_config},
};
use rustls::{
    client::danger::ServerCertVerifier,
    pki_types::{CertificateDer, ServerName, UnixTime},
};

#[allow(deprecated)]
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[test]
fn insecure_dev_accepts_any_server_certificate_but_stays_tls13_alpn() {
    let provider = ring_provider();
    let verifier = InsecureDevVerifier::new(provider.clone());
    let name = ServerName::try_from("relay.example").unwrap();
    let now = UnixTime::since_unix_epoch(Duration::from_secs(0));

    for bytes in [vec![], vec![1, 2, 3], vec![9; 64]] {
        let cert = CertificateDer::from(bytes);
        assert!(
            verifier
                .verify_server_cert(&cert, &[], &name, &[], now)
                .is_ok()
        );
    }
    assert_eq!(
        verifier.supported_verify_schemes(),
        provider
            .signature_verification_algorithms
            .supported_schemes()
    );

    let profile = ClientProfile::insecure_dev();
    assert_eq!(profile, ClientProfile::InsecureDev);
    let config = tls_config(profile, provider.clone()).unwrap();
    assert_eq!(config.alpn_protocols, vec![moqumoqu::ALPN.to_vec()]);
    assert!(Arc::ptr_eq(config.crypto_provider(), &provider));
}
