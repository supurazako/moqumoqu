//! Client TLS configuration for the explicit security profiles.

use std::sync::Arc;

use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};

use crate::ClientProfile;

/// Accepts only the exact pinned relay leaf certificate.
///
/// Certificate time validity is not checked, so the device does not need a
/// synchronized clock; exact certificate matching still prevents another
/// server from impersonating the relay.
#[derive(Debug)]
pub struct PinnedCert {
    cert: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl PinnedCert {
    pub fn new(cert_der: impl Into<Vec<u8>>, provider: Arc<CryptoProvider>) -> Self {
        Self {
            cert: cert_der.into(),
            provider,
        }
    }
}

impl ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if !self.cert.is_empty() && end_entity.as_ref() == self.cert.as_slice() {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Development-only verifier that accepts any server certificate.
///
/// Available only with the `insecure-dev` feature. It still delegates
/// handshake signature checks to the selected crypto provider.
#[cfg(feature = "insecure-dev")]
#[derive(Debug)]
pub struct InsecureDevVerifier {
    provider: Arc<CryptoProvider>,
}

#[cfg(feature = "insecure-dev")]
impl InsecureDevVerifier {
    pub fn new(provider: Arc<CryptoProvider>) -> Self {
        Self { provider }
    }
}

#[cfg(feature = "insecure-dev")]
impl ServerCertVerifier for InsecureDevVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Builds a TLS 1.3 client config for `profile` with the MOQT ALPN.
///
/// `LocalPinned` requires a non-empty relay leaf certificate and rejects any
/// other certificate. `InsecureDev` is only compiled with `insecure-dev` and
/// logs a warning when configured.
pub fn tls_config(
    profile: ClientProfile<'_>,
    provider: Arc<CryptoProvider>,
) -> Result<rustls::ClientConfig, rustls::Error> {
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?;
    let mut config = match profile {
        ClientProfile::LocalPinned { cert_der } => {
            if cert_der.is_empty() {
                return Err(rustls::Error::General(
                    "pinned relay certificate must not be empty".into(),
                ));
            }
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(PinnedCert::new(cert_der, provider)))
                .with_no_client_auth()
        }
        ClientProfile::Managed {
            cert_der,
            auth_token,
        } => {
            if cert_der.is_empty() {
                return Err(rustls::Error::General(
                    "pinned relay certificate must not be empty".into(),
                ));
            }
            if auth_token.is_empty() {
                return Err(rustls::Error::General(
                    "managed auth token must not be empty".into(),
                ));
            }
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(PinnedCert::new(cert_der, provider)))
                .with_no_client_auth()
        }
        #[cfg(feature = "insecure-dev")]
        ClientProfile::InsecureDev => {
            log::warn!(
                "InsecureDev client profile enabled: TLS certificate verification is disabled"
            );
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(InsecureDevVerifier::new(provider)))
                .with_no_client_auth()
        }
    };
    config.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    Ok(config)
}
