//! Minimal MOQT client for M5Stack Basic.
//!
//! Connects to the relay over raw QUIC with ALPN `moqt-22`, publishes the text
//! track, subscribes to it, and shows the latest received object.

use std::{
    error::Error,
    net::UdpSocket,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};

use esp_idf_svc::io::vfs::MountedEventfs;
use hmac::{KeyInit as _, Mac as _};

use crate::quic_crypto_provider;

const NAMESPACE: &[u8] = b"moqumoqu";
const TRACK: &[u8] = b"text";
const REQUEST_ID: u64 = 0;
/// Largest object payload we accept; larger objects are rejected by header.
const MAX_OBJECT_BYTES: usize = 16 * 1024;
const MAX_RECEIVE_BUFFER: usize = MAX_OBJECT_BYTES + 1024;

/// Most recent text object, for the display to show.
pub static LAST_MESSAGE: Mutex<String> = Mutex::new(String::new());
/// Queue of texts waiting to be published once the connection is ready.
static PUBLISH_QUEUE: OnceLock<tokio::sync::mpsc::UnboundedSender<String>> = OnceLock::new();

pub fn run() -> Result<(), Box<dyn Error>> {
    let _eventfs = MountedEventfs::mount(1)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    runtime.block_on(subscribe())
}


async fn subscribe() -> Result<(), Box<dyn Error>> {
    let (publish_tx, publish_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = PUBLISH_QUEUE.set(publish_tx);
    let server_addr: std::net::SocketAddr = env!("QUIC_SERVER_ADDR").parse()?;
    let provider = Arc::new(quic_crypto_provider::provider());
    let server_cert: &[u8] = include_bytes!(env!("QUIC_SERVER_CERT_PATH"));
    let mut tls_config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCert {
            cert: server_cert.to_vec(),
            provider,
        }))
        .with_no_client_auth();
    tls_config.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    let quic_config = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)?;
    let mut client_config = noq::ClientConfig::new(Arc::new(quic_config));
    let mut transport = noq::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(2u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(4096u32.into())
        .receive_window(8_192u32.into())
        .send_window(8_192);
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
    if server_setup.kind != moqumoqu::control::SETUP {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("expected SETUP, got {:#x}", server_setup.kind).into());
    }
    log::info!("SETUP exchange complete");
    tokio::spawn(watch_control(connection.clone(), server_control));

    // Publish the text track first, so the relay has a publisher for it and
    // our own SUBSCRIBE below can be accepted.
    let (mut publish_send, mut publish_recv) = connection.open_bi().await?;
    publish_send
        .write_all(&moqumoqu::control::encode_publish(
            1,
            &[NAMESPACE],
            TRACK,
            1,
        ))
        .await?;
    let publish_response = read_message(&mut publish_recv).await?;
    if publish_response.kind != moqumoqu::control::REQUEST_OK {
        return Err(format!("PUBLISH rejected: kind {:#x}", publish_response.kind).into());
    }
    log::info!("Publishing moqt://{authority}");

    // Keep the PUBLISH request stream open while we publish.
    let _publish_streams = (publish_send, publish_recv);
    let serve_connection = connection.clone();
    tokio::spawn(async move {
        if let Err(error) = serve_requests(serve_connection).await {
            log::warn!("serve_requests ended: {error}");
        }
    });
    let publish_connection = connection.clone();
    tokio::spawn(async move {
        if let Err(error) = publish_text_objects(publish_connection, publish_rx).await {
            log::warn!("publish_text_objects ended: {error}");
        }
    });

    tokio::spawn(async {
        // Give a PC subscriber time to attach, then announce the device.
        tokio::time::sleep(Duration::from_secs(8)).await;
        publish_text("M5Stack ready");
    });

    let bench = bench_plan();
    if let Some(plan) = bench.clone() {
        let bench_connection = connection.clone();
        tokio::spawn(async move {
            if let Err(error) = bench_publish(bench_connection, plan).await {
                log::warn!("bench ended: {error}");
            }
        });
    }

    if bench.is_some() {
        // Bench mode measures the publish path only: keep the connection open
        // without subscribing to our own track.
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }

    let (mut request_send, mut request_recv) = connection.open_bi().await?;
    request_send
        .write_all(&moqumoqu::control::encode_subscribe(
            REQUEST_ID, &[NAMESPACE], TRACK,
        ))
        .await?;
    let response = read_message(&mut request_recv).await?;
    match response.kind {
        moqumoqu::control::SUBSCRIBE_OK => {
            let ok = moqumoqu::control::parse_subscribe_ok_full(&response.payload)?;
            log::info!(
                "Subscribed to moqt://{authority} (track alias {}, {} parameters, {} properties)",
                ok.track_alias,
                ok.parameters.len(),
                ok.properties.len()
            );
        }
        moqumoqu::control::REQUEST_ERROR => {
            let error = moqumoqu::control::parse_request_error(&response.payload)?;
            return Err(format!(
                "SUBSCRIBE rejected: code {:#x}, {}",
                error.code, error.reason
            )
            .into());
        }
        kind => {
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            return Err(format!("unexpected response {kind:#x}").into());
        }
    }

    // Keep the request stream open for the subscription's lifetime.
    let _request_streams = (request_send, request_recv);

    loop {
        let stream = match connection.accept_uni().await {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("Relay session ended: {error}");
                return Ok(());
            }
        };
        tokio::spawn(async move {
            if let Err(error) = read_data_stream(stream).await {
                log::warn!("data stream ended: {error}");
            }
        });
    }
}

/// Reads the relay's control stream for the session's lifetime.
async fn watch_control(connection: noq::Connection, mut recv: noq::RecvStream) {
    let mut buffer = Vec::new();
    loop {
        let mut chunk = [0u8; 512];
        match recv.read(&mut chunk).await {
            Ok(Some(n)) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            _ => {
                log::warn!("Relay control stream closed; ending the session");
                connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                return;
            }
        }

        while let Ok(message) = moqumoqu::control::parse_message(&buffer) {
            match message.kind {
                moqumoqu::control::GOAWAY => match moqumoqu::control::parse_goaway(message.payload) {
                    Ok(goaway) => log::warn!(
                        "GOAWAY: timeout {} ms, new session {:?}",
                        goaway.timeout,
                        goaway.new_session_uri
                    ),
                    Err(_) => log::warn!("Malformed GOAWAY"),
                },
                kind => {
                    log::error!("unexpected control message: {kind:#x}");
                    connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                    return;
                }
            }
            let consumed = message.consumed;
            buffer.drain(..consumed);
        }
    }
}

/// Answers the relay's upstream SUBSCRIBE with REQUEST_OK and keeps the
/// request stream open so published objects keep flowing.
async fn serve_requests(connection: noq::Connection) -> Result<(), Box<dyn Error>> {
    loop {
        let (mut send, mut recv) = connection.accept_bi().await?;
        let close_connection = connection.clone();
        tokio::spawn(async move {
            let Ok(message) = read_message(&mut recv).await else {
                return;
            };
            if message.kind == moqumoqu::control::SUBSCRIBE {
                let _ = send
                    .write_all(&moqumoqu::control::encode_subscribe_ok(1))
                    .await;
                log::info!("Accepted a subscription from the relay");
                let mut buffer = [0u8; 64];
                while let Ok(Some(n)) = recv.read(&mut buffer).await {
                    if n == 0 {
                        break;
                    }
                }
            } else if moqumoqu::control::is_request(message.kind) {
                let _ = send
                    .write_all(&moqumoqu::control::encode_request_error(
                        moqumoqu::control::request_error_code::NOT_SUPPORTED,
                        0,
                        b"not supported",
                    ))
                    .await;
            } else {
                log::error!("unknown request message: {:#x}", message.kind);
                close_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            }
        });
    }
}

/// Benchmark groups to publish: either one size or a fixed sweep.
fn bench_plan() -> Option<Vec<(usize, u64)>> {
    let count = option_env!("BENCH_OBJECT_COUNT")
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    if option_env!("BENCH_SWEEP").is_some() {
        return Some(vec![
            (1024, count),
            (4096, count),
            (8192, count),
            (16384, count),
            (32768, count),
        ]);
    }
    let size = option_env!("BENCH_OBJECT_SIZE")?.parse().ok()?;
    Some(vec![(size, count)])
}

fn free_internal_heap() -> u32 {
    // Reads heap statistics only.
    unsafe { esp_idf_svc::sys::esp_get_free_internal_heap_size() }
}

fn largest_internal_block() -> usize {
    let caps = esp_idf_svc::sys::MALLOC_CAP_INTERNAL | esp_idf_svc::sys::MALLOC_CAP_8BIT;
    // Reads heap statistics only.
    unsafe { esp_idf_svc::sys::heap_caps_get_largest_free_block(caps) }
}

/// Publishes a fixed-size burst on the text track, for measuring limits.
async fn bench_publish(
    connection: noq::Connection,
    plan: Vec<(usize, u64)>,
) -> Result<(), Box<dyn Error>> {
    tokio::time::sleep(Duration::from_secs(10)).await;
    let mut group_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);

    for (size, count) in plan {
        log::info!(
            "bench group: {count} objects of {size} bytes, free heap {}, largest block {}",
            free_internal_heap(),
            largest_internal_block()
        );
        for index in 0..count {
            let start = Instant::now();
            // Stream the payload instead of buffering the whole object.
            let mut header = moqumoqu::data::encode_subgroup_header(1, group_id, 128, true);
            moqumoqu::varint::put(&mut header, 0); // object id delta
            moqumoqu::varint::put(&mut header, size as u64);

            let mut stream = connection.open_uni().await?;
            stream.write_all(&header).await?;
            let chunk = [b'x'; 512];
            let mut remaining = size;
            while remaining > 0 {
                let n = remaining.min(chunk.len());
                stream.write_all(&chunk[..n]).await?;
                remaining -= n;
            }
            stream.finish()?;
            log::info!(
                "bench {index}: {size} bytes in {} ms, free heap {}, largest block {}",
                start.elapsed().as_millis(),
                free_internal_heap(),
                largest_internal_block()
            );
            group_id += 1;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    log::info!("bench complete");
    Ok(())
}

/// Publishes one subgroup stream per queued text message.
async fn publish_text_objects(
    connection: noq::Connection,
    mut queue: tokio::sync::mpsc::UnboundedReceiver<String>,
) -> Result<(), Box<dyn Error>> {
    const TRACK_ALIAS: u64 = 1;
    let mut group_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);

    while let Some(text) = queue.recv().await {
        let mut stream = connection.open_uni().await?;
        let mut bytes = moqumoqu::data::encode_subgroup_header(TRACK_ALIAS, group_id, 128, true);
        bytes.extend_from_slice(&moqumoqu::data::encode_object(0, text.as_bytes()));
        stream.write_all(&bytes).await?;
        stream.finish()?;
        log::info!("Published text: {text}");
        group_id += 1;
    }
    Ok(())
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
            if let Ok((kind, _)) = moqumoqu::varint::get(&buffer) {
                if moqumoqu::data::is_padding_stream(kind) {
                    let mut chunk = [0u8; 512];
                    while let Ok(Some(n)) = stream.read(&mut chunk).await {
                        if n == 0 {
                            break;
                        }
                    }
                    return Ok(());
                }
            }
            if let Ok((parsed, consumed)) = moqumoqu::data::parse_subgroup_header(&buffer) {
                buffer.drain(..consumed);
                header = Some(parsed);
            }
        }

        if let Some(parsed) = header {
            if let Ok(object_header) = moqumoqu::data::parse_object_header(
                &buffer,
                previous_object_id,
                parsed.has_properties,
            ) {
                if let Some(payload_len) = object_header.payload_len {
                    if payload_len > MAX_OBJECT_BYTES {
                        log::warn!(
                            "Object of {payload_len} bytes exceeds the {} byte limit; dropping the stream",
                            MAX_OBJECT_BYTES
                        );
                        return Ok(());
                    }
                }
            }

            while let Ok((object, consumed)) =
                moqumoqu::data::parse_object(&buffer, previous_object_id, parsed.has_properties)
            {
                if let Some(payload) = object.payload {
                    if payload.len() > 256 {
                        log::info!("Object: {} bytes", payload.len());
                    } else {
                        let text = String::from_utf8_lossy(payload);
                        log::info!("Text object: {text}");
                        if let Ok(mut last) = LAST_MESSAGE.lock() {
                            last.clear();
                            last.push_str(&text);
                        }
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
            Some(n) if n > 0 => {
                if buffer.len() + n > MAX_RECEIVE_BUFFER {
                    log::warn!(
                        "Object exceeds {} bytes; dropping the stream",
                        MAX_RECEIVE_BUFFER
                    );
                    return Ok(());
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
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

/// Accepts only the pinned relay certificate. Time validity is not checked, so
/// the device does not need a synchronized clock; the exact certificate match
/// still prevents another server from impersonating the relay.
#[derive(Debug)]
struct PinnedCert {
    cert: Vec<u8>,
    provider: Arc<rustls::crypto::CryptoProvider>,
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
        if end_entity.as_ref() == self.cert.as_slice() {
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
