//! Native QUIC 0-RTT probe for the local relay.
//!
//! Run with:
//! `cargo run -p relay --example zero_rtt_probe -- <cert.der> <addr>`

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use noq::{Endpoint, RecvStream};
use rustls::pki_types::CertificateDer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("could not install the probe crypto provider");
    let mut args = std::env::args().skip(1);
    let cert_file = args
        .next()
        .ok_or("usage: zero_rtt_probe <cert.der> <addr>")?;
    let server = args
        .next()
        .ok_or("usage: zero_rtt_probe <cert.der> <addr>")?
        .parse()?;
    let cert = std::fs::read(cert_file)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert))?;
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    tls.enable_early_data = true;
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let endpoint = Endpoint::client("0.0.0.0:0".parse()?)?;
    endpoint.set_default_client_config(noq::ClientConfig::new(Arc::new(quic)));

    // First connection obtains a TLS resumption ticket.
    let first = endpoint.connect(server, "localhost")?.await?;
    first.handshake_confirmed().await?;
    let mut control = first.open_uni().await?;
    control
        .write_all(&moqumoqu::control::encode_setup(b"/", b"localhost"))
        .await?;
    let mut server_control = first.accept_uni().await?;
    let (kind, _) = read_message(&mut server_control).await?;
    println!("first connection SETUP={kind:#x}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    first.close(0u32.into(), b"ticket received");
    let _ = first.closed().await;

    // Second connection attempts 0-RTT.
    let connecting = endpoint.connect(server, "localhost")?;
    let (connection, accepted) = match connecting.into_0rtt() {
        Ok(pair) => pair,
        Err(connecting) => {
            let connection = connecting.await?;
            println!("zero_rtt=unavailable (no resumption ticket)");
            connection.close(0u32.into(), b"no 0-RTT");
            endpoint.wait_idle().await;
            return Ok(());
        }
    };
    let mut control = connection.open_uni().await?;
    control
        .write_all(&moqumoqu::control::encode_setup(b"/", b"localhost"))
        .await?;
    let (mut request_send, mut request_recv) = connection.open_bi().await?;
    request_send
        .write_all(&moqumoqu::control::encode_subscribe(
            0,
            &[b"moqumoqu"],
            b"video",
        ))
        .await?;

    let mut server_control = connection.accept_uni().await?;
    let (kind, _) = read_message(&mut server_control).await?;
    let (response_kind, _) = read_message(&mut request_recv).await?;
    let accepted = accepted.await;
    println!("zero_rtt={accepted} server_SETUP={kind:#x} SUBSCRIBE_response={response_kind:#x}");
    let _ = request_send.finish();
    let _ = control.finish();
    connection.close(0u32.into(), b"probe done");
    endpoint.wait_idle().await;
    Ok(())
}

async fn read_message(
    recv: &mut RecvStream,
) -> Result<(u64, Vec<u8>), Box<dyn Error + Send + Sync>> {
    let mut kind_bytes = Vec::new();
    let kind = loop {
        let mut byte = [0u8; 1];
        recv.read_exact(&mut byte).await?;
        kind_bytes.push(byte[0]);
        if let Ok((kind, _)) = moqumoqu::varint::get(&kind_bytes) {
            break kind;
        }
        if kind_bytes.len() >= 9 {
            return Err("invalid message type".into());
        }
    };
    let mut length = [0u8; 2];
    recv.read_exact(&mut length).await?;
    let length = u16::from_be_bytes(length) as usize;
    let mut payload = vec![0u8; length];
    recv.read_exact(&mut payload).await?;
    Ok((kind, payload))
}
