//! QUIC connection bootstrap for MOQT clients using an explicit security profile.

use std::{
    fmt,
    net::{SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use rustls::crypto::CryptoProvider;

use crate::{ClientProfile, reset::ResetKey, tls};

/// Parameters for establishing a raw-QUIC connection to a MOQT server.
pub struct ConnectOptions<'a> {
    pub server_addr: SocketAddr,
    pub server_name: &'a str,
    pub profile: ClientProfile<'a>,
    pub provider: Arc<CryptoProvider>,
    pub transport: noq::TransportConfig,
    pub handshake_timeout: Duration,
}

#[derive(Debug)]
pub enum ConnectError {
    Tls(rustls::Error),
    NoCipherSuite(noq::crypto::rustls::NoInitialCipherSuite),
    Random(getrandom::Error),
    Socket(std::io::Error),
    Endpoint(std::io::Error),
    Connect(noq::ConnectError),
    Handshake(noq::ConnectionError),
    Timeout(Duration),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tls(error) => write!(formatter, "TLS config failed: {error}"),
            Self::NoCipherSuite(error) => write!(formatter, "QUIC cipher suite failed: {error}"),
            Self::Random(error) => write!(formatter, "could not generate reset key: {error}"),
            Self::Socket(error) => write!(formatter, "UDP socket bind failed: {error}"),
            Self::Endpoint(error) => write!(formatter, "QUIC endpoint init failed: {error}"),
            Self::Connect(error) => write!(formatter, "QUIC connect failed: {error}"),
            Self::Handshake(error) => write!(formatter, "QUIC handshake failed: {error}"),
            Self::Timeout(timeout) => {
                write!(formatter, "QUIC handshake timed out after {timeout:?}")
            }
        }
    }
}

impl std::error::Error for ConnectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Tls(error) => Some(error),
            Self::NoCipherSuite(error) => Some(error),
            Self::Random(error) => Some(error),
            Self::Socket(error) => Some(error),
            Self::Endpoint(error) => Some(error),
            Self::Connect(error) => Some(error),
            Self::Handshake(error) => Some(error),
            Self::Timeout(_) => None,
        }
    }
}

/// Connects to a MOQT relay using the selected security profile and the
/// `moqumoqu` ALPN.
///
/// The returned endpoint must be kept alive for the connection's lifetime.
pub async fn connect(
    options: ConnectOptions<'_>,
) -> Result<(noq::Endpoint, noq::Connection), ConnectError> {
    let tls_config =
        tls::tls_config(options.profile, options.provider).map_err(ConnectError::Tls)?;
    let quic_config = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)
        .map_err(ConnectError::NoCipherSuite)?;
    let mut client_config = noq::ClientConfig::new(Arc::new(quic_config));
    client_config.transport_config(Arc::new(options.transport));

    let reset_key = ResetKey::generate().map_err(ConnectError::Random)?;
    let endpoint_config = noq::EndpointConfig::new(Arc::new(reset_key));
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(ConnectError::Socket)?;
    let endpoint = noq::Endpoint::new(endpoint_config, None, socket, Arc::new(noq::TokioRuntime))
        .map_err(ConnectError::Endpoint)?;
    endpoint.set_default_client_config(client_config);

    let connecting = endpoint
        .connect(options.server_addr, options.server_name)
        .map_err(ConnectError::Connect)?;
    let connection = tokio::time::timeout(options.handshake_timeout, connecting)
        .await
        .map_err(|_| ConnectError::Timeout(options.handshake_timeout))?
        .map_err(ConnectError::Handshake)?;
    Ok((endpoint, connection))
}
