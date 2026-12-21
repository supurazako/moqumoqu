//! Minimal MOQT client for M5Stack Basic.
//!
//! Connects to the relay over raw QUIC with ALPN `moqt-22`, publishes the text
//! track, subscribes to it, and shows the latest received object.

use std::{
    error::Error,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use esp_idf_svc::io::vfs::MountedEventfs;
use moqumoqu_client::{
    ClientProfile,
    connect::{ConnectOptions, connect},
    control::read_message,
    session::exchange_setup,
    stream::{StreamReadError, read_stream_objects},
};
use moqumoqu_esp::{
    provisioning::DeviceConfig,
    quic_crypto_provider,
};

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

pub fn run(config: &DeviceConfig) -> Result<(), Box<dyn Error>> {
    let _eventfs = MountedEventfs::mount(1)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    runtime.block_on(subscribe(config))
}


async fn subscribe(config: &DeviceConfig) -> Result<(), Box<dyn Error>> {
    let (publish_tx, publish_rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = PUBLISH_QUEUE.set(publish_tx);
    let server_addr = config.relay_addr;
    let provider = Arc::new(quic_crypto_provider::provider());
    let server_cert: &[u8] = &config.relay_cert_der;
    let mut transport = noq::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(2u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(4096u32.into())
        .receive_window(8_192u32.into())
        .send_window(8_192);

    log::info!("Connecting to MOQT relay at {server_addr}");
    let profile = if config.auth_token.is_empty() {
        ClientProfile::local_pinned(server_cert)
    } else {
        ClientProfile::managed(server_cert, config.auth_token.as_bytes())
    };
    let (_endpoint, connection) = connect(ConnectOptions {
        server_addr,
        server_name: "localhost",
        profile,
        provider,
        transport,
        handshake_timeout: Duration::from_secs(10),
    })
    .await?;
    log::info!("QUIC connection established");

    let authority = server_addr.to_string();
    let setup_message = moqumoqu::control::encode_setup(b"/", authority.as_bytes());
    let control = match exchange_setup(&connection, &setup_message).await {
        Ok(control) => control,
        Err(error) => {
            if matches!(
                error,
                moqumoqu_client::session::SetupError::UnexpectedMessage(_)
            ) {
                connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            }
            return Err(error.into());
        }
    };
    let _control_send = control.send;
    let server_control = control.recv;
    log::info!("SETUP exchange complete");
    tokio::spawn(watch_control(connection.clone(), server_control));

    // Publish the text track first, so the relay has a publisher for it and
    // our own SUBSCRIBE below can be accepted.
    let (mut publish_send, mut publish_recv) = connection.open_bi().await?;
    let mut publish_parameters = vec![moqumoqu::params::Entry {
        kind: moqumoqu::params::FORWARD,
        value: moqumoqu::params::Value::Uint8(1),
    }];
    moqumoqu::auth::add_bearer_parameter(
        &mut publish_parameters,
        config.auth_token.as_bytes(),
    )?;
    publish_send
        .write_all(&moqumoqu::control::encode_publish_with_parameters(
            1,
            &[NAMESPACE],
            TRACK,
            1,
            &publish_parameters,
            &[],
        )?)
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
    let mut request_parameters = moqumoqu::control::subscribe_parameters(
        moqumoqu::control::LocationFilter::NextObject,
        &[],
        0,
        0,
        None,
    )?;
    moqumoqu::auth::add_bearer_parameter(
        &mut request_parameters,
        config.auth_token.as_bytes(),
    )?;
    request_send
        .write_all(&moqumoqu::control::encode_subscribe_with_parameters(
            REQUEST_ID,
            &[NAMESPACE],
            TRACK,
            &request_parameters,
        )?)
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

async fn read_data_stream(mut stream: noq::RecvStream) -> Result<(), Box<dyn Error>> {
    let result = read_stream_objects(
        &mut stream,
        MAX_OBJECT_BYTES,
        MAX_RECEIVE_BUFFER,
        |object| {
            if let Some(payload) = object.object.payload {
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
        },
    )
    .await;
    match result {
        Ok(()) => Ok(()),
        Err(StreamReadError::ObjectTooLarge { len, limit }) => {
            log::warn!(
                "Object of {len} bytes exceeds the {limit} byte limit; dropping the stream"
            );
            Ok(())
        }
        Err(StreamReadError::BufferLimit { limit }) => {
            log::warn!("Object exceeds {limit} bytes; dropping the stream");
            Ok(())
        }
        Err(error) => Err(error.into()),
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
