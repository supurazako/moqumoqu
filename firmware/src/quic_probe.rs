use std::{
    error::Error,
    net::UdpSocket,
    sync::Arc,
    time::{Duration, Instant},
};

use esp_idf_svc::{
    hal::delay::FreeRtos,
    io::vfs::MountedEventfs,
    sntp::{EspSntp, SyncStatus},
};
use hmac::{KeyInit as _, Mac as _};

use crate::quic_crypto_provider;

pub fn run() -> Result<(), Box<dyn Error>> {
    log_heap("Before QUIC");
    synchronize_clock()?;

    // ESP-IDF requires eventfd to be registered before Tokio initializes I/O.
    let _eventfs = MountedEventfs::mount(1)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    runtime.block_on(connect())
}

fn synchronize_clock() -> Result<(), Box<dyn Error>> {
    let sntp = EspSntp::new_default()?;
    let start = Instant::now();
    log::info!("Synchronizing clock for TLS certificate verification");
    while sntp.get_sync_status() != SyncStatus::Completed {
        if start.elapsed() >= Duration::from_secs(15) {
            return Err("timed out waiting for SNTP clock synchronization".into());
        }
        FreeRtos::delay_ms(100);
    }
    log::info!("Clock synchronized");
    Ok(())
}

async fn connect() -> Result<(), Box<dyn Error>> {
    let provider = Arc::new(quic_crypto_provider::provider());
    let server_cert: &[u8] = include_bytes!(env!("QUIC_SERVER_CERT_PATH"));
    let mut trusted_certs = rustls::RootCertStore::empty();
    trusted_certs.add(server_cert.into())?;
    let tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(trusted_certs)
        .with_no_client_auth();
    let quic_config = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)?;
    let client_config = noq::ClientConfig::new(Arc::new(quic_config));

    // The Endpoint::client shortcut expects ring or aws-lc-rs to supply this key.
    let mut key = [0; 64];
    getrandom::fill(&mut key).map_err(|error| format!("could not generate reset key: {error}"))?;
    let endpoint_config = noq::EndpointConfig::new(Arc::new(ResetKey(key)));
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    let endpoint = noq::Endpoint::new(endpoint_config, None, socket, Arc::new(noq::TokioRuntime))?;
    endpoint.set_default_client_config(client_config);

    let server_addr = env!("QUIC_SERVER_ADDR").parse()?;
    log::info!("Connecting to QUIC server at {server_addr}");
    let connecting = endpoint.connect(server_addr, "localhost")?;
    let connection = tokio::time::timeout(Duration::from_secs(10), connecting)
        .await
        .map_err(|_| "QUIC handshake timed out")??;
    log::info!("QUIC connection established");
    log_heap("After QUIC handshake");
    connection.close(0u8.into(), b"probe complete");
    endpoint.wait_all_draining().await;
    log_heap("After QUIC close");
    Ok(())
}

fn log_heap(stage: &str) {
    let caps = esp_idf_svc::sys::MALLOC_CAP_INTERNAL | esp_idf_svc::sys::MALLOC_CAP_8BIT;
    // These ESP-IDF functions only read heap statistics.
    unsafe {
        log::info!(
            "{stage}: free internal heap {} bytes, largest block {} bytes, minimum ever {} bytes",
            esp_idf_svc::sys::esp_get_free_internal_heap_size(),
            esp_idf_svc::sys::heap_caps_get_largest_free_block(caps),
            esp_idf_svc::sys::esp_get_minimum_free_heap_size(),
        );
    }
}

// Adapted from n0-computer/iroh-esp32-examples, noq-interop/noq-esp32-c6/src/keys.rs.
// See ../LICENSE-iroh-esp32-examples.
struct ResetKey([u8; 64]);

impl ResetKey {
    fn mac(&self, data: &[u8]) -> hmac::Hmac<sha2::Sha256> {
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&self.0)
            .expect("HMAC accepts any key length");
        mac.update(data);
        mac
    }
}

impl noq::crypto::HmacKey for ResetKey {
    fn sign(&self, data: &[u8], signature_out: &mut [u8]) {
        signature_out.copy_from_slice(&self.mac(data).finalize().into_bytes());
    }

    fn signature_len(&self) -> usize {
        32
    }

    fn verify(&self, data: &[u8], signature: &[u8]) -> Result<(), noq::crypto::CryptoError> {
        self.mac(data)
            .verify_slice(signature)
            .map_err(|_| noq::crypto::CryptoError)
    }
}
