//! Host-only WebTransport gateway for MOQT over native QUIC.
//!
//! Each WebTransport session gets one native QUIC connection to the local
//! relay. Streams and datagrams are forwarded byte-for-byte; MOQT parsing
//! stays in the relay and client.

use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use web_transport_noq::http::StatusCode;
use web_transport_noq::noq;
use web_transport_noq::proto::ConnectResponse;
use web_transport_noq::{Request, ServerBuilder, Session};

/// Gateway configuration.
#[derive(Clone)]
pub struct GatewayConfig {
    pub bind: SocketAddr,
    pub cert_file: String,
    pub key_file: String,
    pub relay: SocketAddr,
    pub relay_cert_file: String,
    pub relay_authority: String,
}

pub async fn run(config: GatewayConfig) -> Result<(), Box<dyn Error + Send + Sync>> {
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(&config.cert_file)?.collect::<Result<_, _>>()?;
    let key = PrivateKeyDer::from_pem_file(&config.key_file)?;
    let mut server = ServerBuilder::new()
        .with_addr(config.bind)
        .with_certificate(certs, key)?;
    log::info!(
        "WebTransport gateway listening on {} (ALPN h3), relay {}",
        config.bind,
        config.relay
    );

    loop {
        let Some(request) = server.accept().await else {
            break;
        };
        let config = config.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_request(request, config).await {
                log::warn!("WebTransport session failed: {error}");
            }
        });
    }
    Ok(())
}

async fn handle_request(
    request: Request,
    config: GatewayConfig,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if !request.protocols.iter().any(|protocol| protocol == "moqt-22") {
        log::warn!(
            "rejecting WebTransport request without moqt-22: {:?}",
            request.protocols
        );
        request.reject(StatusCode::BAD_REQUEST).await?;
        return Ok(());
    }
    let response = ConnectResponse::new(StatusCode::OK).with_protocol("moqt-22");
    let session = request.respond(response).await?;
    log::info!("WebTransport session accepted for {}", session.request().map_or("?", |r| r.url.path()));

    let (endpoint, relay) = connect_relay(&config).await?;
    bridge(session, relay).await;
    drop(endpoint);
    Ok(())
}

async fn connect_relay(
    config: &GatewayConfig,
) -> Result<(noq::Endpoint, noq::Connection), Box<dyn Error + Send + Sync>> {
    let cert = std::fs::read(&config.relay_cert_file)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.into())?;
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let client_config = noq::ClientConfig::new(Arc::new(quic));
    let endpoint = noq::Endpoint::client("0.0.0.0:0".parse()?)?;
    endpoint.set_default_client_config(client_config);
    let connection = endpoint
        .connect(config.relay, &config.relay_authority)?
        .await?;
    Ok((endpoint, connection))
}

async fn bridge(session: Session, relay: noq::Connection) {
    // WebTransport -> native relay streams.
    spawn_uni_wt_to_relay(session.clone(), relay.clone());
    spawn_bi_wt_to_relay(session.clone(), relay.clone());
    spawn_uni_relay_to_wt(session.clone(), relay.clone());
    spawn_bi_relay_to_wt(session.clone(), relay.clone());

    // Datagrams in both directions.
    let wt_datagrams = session.clone();
    let relay_datagrams = relay.clone();
    tokio::spawn(async move {
        loop {
            let Ok(data) = wt_datagrams.read_datagram().await else {
                break;
            };
            if relay_datagrams.send_datagram(data).is_err() {
                break;
            }
        }
    });
    let wt_datagrams = session.clone();
    let relay_datagrams = relay.clone();
    tokio::spawn(async move {
        loop {
            let Ok(data) = relay_datagrams.read_datagram().await else {
                break;
            };
            if wt_datagrams.send_datagram(data).is_err() {
                break;
            }
        }
    });

    tokio::select! {
        _ = session.closed() => {
            relay.close(0u32.into(), b"webtransport closed");
        }
        _ = relay.closed() => {
            session.close(0, b"relay closed");
        }
    }
}

fn spawn_uni_wt_to_relay(session: Session, relay: noq::Connection) {
    tokio::spawn(async move {
        loop {
            let Ok(recv) = session.accept_uni().await else {
                break;
            };
            let Ok(send) = relay.open_uni().await else {
                break;
            };
            tokio::spawn(pump_wt_to_noq(recv, send));
        }
    });
}

fn spawn_bi_wt_to_relay(session: Session, relay: noq::Connection) {
    tokio::spawn(async move {
        loop {
            let Ok((wt_send, wt_recv)) = session.accept_bi().await else {
                break;
            };
            let Ok((relay_send, relay_recv)) = relay.open_bi().await else {
                break;
            };
            tokio::spawn(pump_wt_to_noq(wt_recv, relay_send));
            tokio::spawn(pump_noq_to_wt(relay_recv, wt_send));
        }
    });
}

fn spawn_uni_relay_to_wt(session: Session, relay: noq::Connection) {
    tokio::spawn(async move {
        loop {
            let Ok(recv) = relay.accept_uni().await else {
                break;
            };
            let Ok(send) = session.open_uni().await else {
                break;
            };
            tokio::spawn(pump_noq_to_wt(recv, send));
        }
    });
}

fn spawn_bi_relay_to_wt(session: Session, relay: noq::Connection) {
    tokio::spawn(async move {
        loop {
            let Ok((relay_send, relay_recv)) = relay.accept_bi().await else {
                break;
            };
            let Ok((wt_send, wt_recv)) = session.open_bi().await else {
                break;
            };
            tokio::spawn(pump_noq_to_wt(relay_recv, wt_send));
            tokio::spawn(pump_wt_to_noq(wt_recv, relay_send));
        }
    });
}

async fn pump_wt_to_noq(mut recv: web_transport_noq::RecvStream, mut send: noq::SendStream) {
    let mut buffer = [0u8; 8192];
    loop {
        match recv.read(&mut buffer).await {
            Ok(Some(n)) if n > 0 => {
                if send.write_all(&buffer[..n]).await.is_err() {
                    break;
                }
            }
            _ => break,
        }
    }
    let _ = send.finish();
}

async fn pump_noq_to_wt(mut recv: noq::RecvStream, mut send: web_transport_noq::SendStream) {
    let mut buffer = [0u8; 8192];
    loop {
        match recv.read(&mut buffer).await {
            Ok(Some(n)) if n > 0 => {
                if send.write_all(&buffer[..n]).await.is_err() {
                    break;
                }
            }
            _ => break,
        }
    }
    let _ = send.finish();
}
