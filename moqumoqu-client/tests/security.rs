//! Security properties of the reusable client foundation.

use std::{sync::Arc, time::Duration};

use moqumoqu_client::{
    ClientProfile,
    reset::ResetKey,
    tls::{PinnedCert, tls_config},
};
use noq::crypto::HmacKey as _;
use rustls::{
    CertificateError,
    client::danger::ServerCertVerifier,
    pki_types::{CertificateDer, ServerName, UnixTime},
};

#[allow(deprecated)]
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[test]
fn pinned_cert_accepts_only_the_exact_relay_leaf() {
    let provider = ring_provider();
    let pinned = vec![1, 2, 3, 4];
    let verifier = PinnedCert::new(pinned.clone(), provider.clone());
    let name = ServerName::try_from("relay.example").unwrap();
    let now = UnixTime::since_unix_epoch(Duration::from_secs(0));

    let exact = CertificateDer::from(pinned.clone());
    assert!(
        verifier
            .verify_server_cert(&exact, &[], &name, &[], now)
            .is_ok()
    );

    for different in [
        vec![1, 2, 3, 5],
        vec![0, 1, 2, 3, 4],
        vec![1, 2, 3, 4, 0],
        Vec::new(),
    ] {
        let cert = CertificateDer::from(different);
        assert!(matches!(
            verifier.verify_server_cert(&cert, &[], &name, &[], now),
            Err(rustls::Error::InvalidCertificate(
                CertificateError::UnknownIssuer
            ))
        ));
    }

    // Extra intermediates do not replace the pinned leaf.
    let other = CertificateDer::from(vec![9, 9, 9]);
    assert!(
        verifier
            .verify_server_cert(&exact, &[other.clone()], &name, &[], now)
            .is_ok()
    );
    assert!(
        verifier
            .verify_server_cert(&other, &[exact.clone()], &name, &[], now)
            .is_err()
    );

    let empty_pin = PinnedCert::new(Vec::new(), provider.clone());
    assert!(
        empty_pin
            .verify_server_cert(&CertificateDer::from(Vec::new()), &[], &name, &[], now)
            .is_err()
    );

    let expected = provider
        .signature_verification_algorithms
        .supported_schemes();
    assert!(!expected.is_empty());
    assert_eq!(verifier.supported_verify_schemes(), expected);
}

#[test]
fn tls_config_pins_certificate_alpn_and_provider() {
    let provider = ring_provider();
    let profile = ClientProfile::local_pinned(&[1, 2, 3, 4]);
    assert_eq!(
        profile,
        ClientProfile::LocalPinned {
            cert_der: &[1, 2, 3, 4]
        }
    );
    let config = tls_config(profile, provider.clone()).unwrap();
    assert_eq!(config.alpn_protocols, vec![moqumoqu::ALPN.to_vec()]);
    assert_eq!(config.alpn_protocols, vec![b"moqt-22".to_vec()]);
    assert!(Arc::ptr_eq(config.crypto_provider(), &provider));
}

#[test]
fn local_pinned_profile_rejects_empty_certificate() {
    let provider = ring_provider();
    assert!(tls_config(ClientProfile::local_pinned(&[]), provider).is_err());
}

#[test]
fn managed_profile_keeps_pinning_and_requires_token() {
    let provider = ring_provider();
    let profile = ClientProfile::managed(&[1, 2, 3, 4], b"secret");
    assert_eq!(profile.auth_token(), Some(b"secret".as_slice()));
    assert_eq!(
        profile,
        ClientProfile::Managed {
            cert_der: &[1, 2, 3, 4],
            auth_token: b"secret"
        }
    );
    let config = tls_config(profile, provider.clone()).unwrap();
    assert_eq!(config.alpn_protocols, vec![moqumoqu::ALPN.to_vec()]);
    assert_eq!(ClientProfile::local_pinned(&[1, 2, 3, 4]).auth_token(), None);
    assert!(tls_config(ClientProfile::managed(&[], b"secret"), provider.clone()).is_err());
    assert!(tls_config(ClientProfile::managed(&[1, 2, 3, 4], b""), provider).is_err());
}

#[test]
fn reset_key_is_redacted_authenticated_and_key_bound() {
    let key = ResetKey::from_bytes([7; 64]);
    let other = ResetKey::from_bytes([8; 64]);
    let debug = format!("{key:?}");
    assert_eq!(debug, "ResetKey([REDACTED])");
    assert!(!debug.contains("7, 7"));
    assert_eq!(key.signature_len(), 32);

    let mut signature = [0u8; 32];
    key.sign(b"moqt-22 reset", &mut signature);
    assert!(key.verify(b"moqt-22 reset", &signature).is_ok());
    assert!(key.verify(b"moqt-23 reset", &signature).is_err());
    assert!(other.verify(b"moqt-22 reset", &signature).is_err());

    let mut repeated = [0u8; 32];
    key.sign(b"moqt-22 reset", &mut repeated);
    assert_eq!(signature, repeated);

    for index in [0, 15, 31] {
        let mut tampered = signature;
        tampered[index] ^= 1;
        assert!(key.verify(b"moqt-22 reset", &tampered).is_err());
    }
    assert!(key.verify(b"moqt-22 reset", &signature[..31]).is_err());

    let generated = ResetKey::generate().unwrap();
    let mut generated_signature = [0u8; 32];
    generated.sign(b"moqt", &mut generated_signature);
    assert!(generated.verify(b"moqt", &generated_signature).is_ok());
    assert_eq!(format!("{generated:?}"), "ResetKey([REDACTED])");
}
