//! Relay configuration shared by the server and upstream client code.

use std::net::SocketAddr;

use rustls::pki_types::CertificateDer;

/// A relay or publisher that the local relay can subscribe to.
#[derive(Clone)]
pub struct UpstreamConfig {
    pub addr: SocketAddr,
    pub cert: CertificateDer<'static>,
    /// TLS server name and the AUTHORITY sent in SETUP.
    pub authority: String,
    /// Also publish local namespaces and tracks to this upstream relay.
    pub publish: bool,
}
