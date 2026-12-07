//! Local MOQT relay for the Bad Apple demo. M1: SETUP, PUBLISH_NAMESPACE,
//! PUBLISH, SUBSCRIBE and subgroup/datagram forwarding.

mod cache;
mod filters;
mod session;
mod state;

use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    env_logger::init();

    // The M5Stack crypto provider is stripped to X25519 and AES-128-GCM.
    // Match that profile so the ESP32 and the host tools use the same suite.
    #[allow(deprecated)]
    let mut provider = rustls::crypto::ring::default_provider();
    provider
        .cipher_suites
        .retain(|suite| suite.suite() == rustls::CipherSuite::TLS13_AES_128_GCM_SHA256);
    provider
        .kx_groups
        .retain(|group| group.name() == rustls::NamedGroup::X25519);
    provider
        .install_default()
        .expect("could not install the relay crypto provider");

    let mut bind = "0.0.0.0:14434".to_string();
    let mut cert_file = None;
    let mut key_file = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs a value")?,
            "--cert-file" => cert_file = Some(args.next().ok_or("--cert-file needs a value")?),
            "--key-file" => key_file = Some(args.next().ok_or("--key-file needs a value")?),
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }
    let cert_file = cert_file.ok_or("--cert-file is required")?;
    let key_file = key_file.ok_or("--key-file is required")?;

    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(&cert_file)?.collect::<Result<_, _>>()?;
    let key = PrivateKeyDer::from_pem_file(&key_file)?;
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];

    let quic = noq::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let server_config = noq::ServerConfig::with_crypto(Arc::new(quic));
    let bind_addr: SocketAddr = bind.parse()?;
    let endpoint = noq::Endpoint::server(server_config, bind_addr)?;
    log::info!(
        "relay listening on {} (ALPN {})",
        endpoint.local_addr()?,
        String::from_utf8_lossy(moqumoqu::ALPN)
    );

    let state = Arc::new(tokio::sync::RwLock::new(state::RelayState::new()));
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                log::info!("connection from {}", incoming.remote_address());
                let connection = match incoming.await {
                    Ok(connection) => connection,
                    Err(error) => {
                        log::warn!("QUIC handshake failed: {error}");
                        continue;
                    }
                };
                let state = state.clone();
                tokio::spawn(async move {
                    if let Err(error) = session::handle_connection(connection, state).await {
                        log::warn!("session ended: {error}");
                    }
                });
            }
            _ = &mut shutdown => {
                log::info!("shutting down: sending GOAWAY");
                state::send_goaway_all(&state).await;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                endpoint.close(0u32.into(), b"shutdown");
                break;
            }
        }
    }

    Ok(())
}

async fn shutdown_signal() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        log::error!("could not listen for Ctrl-C: {error}");
    }
}

fn print_usage() {
    eprintln!("usage: relay --cert-file <pem> --key-file <pem> [--bind <addr:port>]");
}
