//! Minimal MOQT subscriber for M5Stack Basic.
//!
//! Connects to the relay over raw QUIC with ALPN `moqt-22`, sends SETUP and
//! SUBSCRIBE, then logs each received text object.

use std::{
    error::Error,
    net::UdpSocket,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use esp_idf_svc::{
    hal::delay::FreeRtos,
    io::vfs::MountedEventfs,
    sntp::{EspSntp, SyncStatus},
};
use hmac::{KeyInit as _, Mac as _};

use crate::quic_crypto_provider;

const NAMESPACE: &[u8] = b"moqumoqu";
const TRACK: &[u8] = b"text";
const REQUEST_ID: u64 = 0;

/// Most recent text object, for the display to show.
pub static LAST_MESSAGE: Mutex<String> = Mutex::new(String::new());
/// Queue of texts waiting to be published once the connection is ready.
static PUBLISH_QUEUE: OnceLock<tokio::sync::mpsc::UnboundedSender<String>> = OnceLock::new();

pub fn run() -> Result<(), Box<dyn Error>> {
    synchronize_clock()?;

    let _eventfs = MountedEventfs::mount(1)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    runtime.block_on(subscribe())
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

async fn subscribe() -> Result<(), Box<dyn Error>> {
    let (publish_tx, mut publish_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = PUBLISH_QUEUE.set(publish_tx);
    tokio::spawn(async move {
        while let Some(text) = publish_rx.recv().await {
            log::info!("Publish queued: {text}");
        }
    });
    let server_addr: std::net::SocketAddr = env!("QUIC_SERVER_ADDR").parse()?;
    let provider = Arc::new(quic_crypto_provider::provider());
    let server_cert: &[u8] = include_bytes!(env!("QUIC_SERVER_CERT_PATH"));
    let mut trusted_certs = rustls::RootCertStore::empty();
    trusted_certs.add(server_cert.into())?;
    let mut tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(trusted_certs)
        .with_no_client_auth();
    tls_config.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    let quic_config = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)?;
    let mut client_config = noq::ClientConfig::new(Arc::new(quic_config));
    let mut transport = noq::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(2u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(4096u32.into())
        .receive_window(16_384u32.into())
        .send_window(16_384);
    client_config.transport_config(Arc::new(transport));

    let mut key = [0; 64];
    getrandom::fill(&mut key).map_err(|error| format!("could not generate reset key: {error}"))?;
    let endpoint_config = noq::EndpointConfig::new(Arc::new(ResetKey(key)));
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    let endpoint = noq::Endpoint::new(endpoint_config, None, socket, Arc::new(noq::TokioRuntime))?;
    endpoint.set_default_client_config(client_config);

    log::info!("Connecting to MOQT relay at {server_addr}");
    let connecting = endpoint.connect(server_addr, "localhost")?;
    let connection = tokio::time::timeout(Duration::from_secs(10), connecting)
        .await
        .map_err(|_| "QUIC handshake timed out")??;
    log::info!("QUIC connection established");

    let mut control_send = connection.open_uni().await?;
    let authority = server_addr.to_string();
    control_send
        .write_all(&moqumoqu::control::encode_setup(
            b"/",
            authority.as_bytes(),
        ))
        .await?;
    let mut server_control = connection.accept_uni().await?;
    let server_setup = read_message(&mut server_control).await?;
    log::info!("SETUP exchange complete (kind {:#x})", server_setup.kind);

    let (mut request_send, mut request_recv) = connection.open_bi().await?;
    request_send
        .write_all(&moqumoqu::control::encode_subscribe(
            REQUEST_ID, &[NAMESPACE], TRACK,
        ))
        .await?;
    let response = read_message(&mut request_recv).await?;
    match response.kind {
        moqumoqu::control::SUBSCRIBE_OK => {
            let alias = moqumoqu::control::parse_subscribe_ok(&response.payload)?;
            log::info!("Subscribed to moqt://{authority} (track alias {alias})");
        }
        moqumoqu::control::REQUEST_ERROR => {
            let error = moqumoqu::control::parse_request_error(&response.payload)?;
            return Err(format!(
                "SUBSCRIBE rejected: code {:#x}, {}",
                error.code, error.reason
            )
            .into());
        }
        kind => return Err(format!("unexpected response {kind:#x}").into()),
    }

    // Keep the request stream open for the subscription's lifetime.
    let _request_streams = (request_send, request_recv);

    loop {
        let stream = connection.accept_uni().await?;
        tokio::spawn(async move {
            if let Err(error) = read_data_stream(stream).await {
                log::warn!("data stream ended: {error}");
            }
        });
    }
}

async fn read_message(
    recv: &mut noq::RecvStream,
) -> Result<moqumoqu::control::Message<'static>, Box<dyn Error>> {
    let mut buffer = Vec::new();
    loop {
        if let Ok(message) = moqumoqu::control::parse_message(&buffer) {
            let payload: &'static [u8] = Box::leak(message.payload.to_vec().into_boxed_slice());
            return Ok(moqumoqu::control::Message {
                kind: message.kind,
                payload,
                consumed: message.consumed,
            });
        }
        let mut chunk = [0u8; 512];
        match tokio::time::timeout(Duration::from_secs(5), recv.read(&mut chunk)).await {
            Ok(Ok(Some(n))) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            Ok(Ok(_)) => return Err("control stream closed".into()),
            Ok(Err(error)) => return Err(error.into()),
            Err(_) => return Err("timed out waiting for a control message".into()),
        }
    }
}

async fn read_data_stream(mut stream: noq::RecvStream) -> Result<(), Box<dyn Error>> {
    let mut buffer = Vec::new();
    let mut header: Option<moqumoqu::data::SubgroupHeader> = None;
    let mut previous_object_id = None;
    let mut eof = false;

    while !eof || !buffer.is_empty() {
        if header.is_none() {
            if let Ok((parsed, consumed)) = moqumoqu::data::parse_subgroup_header(&buffer) {
                buffer.drain(..consumed);
                header = Some(parsed);
            }
        }

        if let Some(parsed) = header {
            while let Ok((object, consumed)) =
                moqumoqu::data::parse_object(&buffer, previous_object_id, parsed.has_properties)
            {
                if let Some(payload) = object.payload {
                    let text = String::from_utf8_lossy(payload);
                    log::info!("Text object: {text}");
                    if let Ok(mut last) = LAST_MESSAGE.lock() {
                        last.clear();
                        last.push_str(&text);
                    }
                }
                previous_object_id = Some(object.object_id);
                buffer.drain(..consumed);
            }
        }

        if eof {
            break;
        }

        let mut chunk = [0u8; 512];
        match stream.read(&mut chunk).await? {
            Some(n) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            _ => eof = true,
        }
    }

    Ok(())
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

/// Queues a text message to publish. Returns false until the client is connected.
pub fn publish_text(text: &str) -> bool {
    match PUBLISH_QUEUE.get() {
        Some(sender) => sender.send(text.to_string()).is_ok(),
        None => {
            log::warn!("Not conncted yet; dropping: {text}");
            false
        }
    }
}
