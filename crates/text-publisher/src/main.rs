//! Publishes and subscribes to plain text objects on a MOQT relay.
//!
//! Usage:
//!   text-publisher publish  --cert <der> --server <host:port> [--namespace moqumoqu] [--track text] [--token <token>] [text...]
//!   text-publisher subscribe --cert <der> --server <host:port> [--namespace moqumoqu] [--track text] [--token <token>]
//!
//! With no text arguments, `publish` sends each line read from stdin.
//! A token can also be supplied through QUIC_AUTH_TOKEN.

use std::{error::Error, io::Write as _, sync::Arc, time::Duration};

use noq::{Connection, Endpoint, RecvStream, SendStream};
use tokio::io::{AsyncBufReadExt, BufReader};

const AUTHORITY: &str = "localhost";

struct ControlMessage {
    kind: u64,
    payload: Vec<u8>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    // The demo uses a self-signed certificate, so post-quantum key exchange is
    // not needed; ring is enough for the test client.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or("missing command: publish or subscribe")?;
    let mut cert = None;
    let mut server = None;
    let mut namespace = "moqumoqu".to_string();
    let mut track = "text".to_string();
    let mut lines = Vec::new();
    let mut stats = false;
    let mut token = std::env::var("QUIC_AUTH_TOKEN").ok();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cert" => cert = Some(args.next().ok_or("--cert needs a path")?),
            "--server" => server = Some(args.next().ok_or("--server needs an address")?),
            "--namespace" => namespace = args.next().ok_or("--namespace needs a value")?,
            "--track" => track = args.next().ok_or("--track needs a value")?,
            "--token" => token = Some(args.next().ok_or("--token needs a value")?),
            "--stats" => stats = true,
            other => lines.push(other.to_string()),
        }
    }

    let token = token.unwrap_or_default();
    moqumoqu_provision::validate_auth_token(&token)?;

    let cert = std::fs::read(cert.ok_or("--cert is required")?)?;
    let server = server
        .ok_or("--server is required")?
        .parse()
        .map_err(|_| "invalid --server address")?;

    let (endpoint, connection) = connect(cert, server).await?;
    let (control_send, control_recv) = open_setup(&connection).await?;

    let result = match command.as_str() {
        "publish" => publish(&connection, &namespace, &track, token.as_bytes(), lines).await,
        "subscribe" => subscribe(&connection, &namespace, &track, token.as_bytes(), stats).await,
        other => Err(format!("unknown command: {other}").into()),
    };

    let _ = control_send;
    let _ = control_recv;
    drop(connection);
    if result.is_ok() {
        endpoint.wait_idle().await;
    }
    result
}

async fn connect(
    cert: Vec<u8>,
    server: std::net::SocketAddr,
) -> Result<(Endpoint, Connection), Box<dyn Error>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.into())?;
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let client_config = noq::ClientConfig::new(Arc::new(quic));

    let endpoint = Endpoint::client("0.0.0.0:0".parse()?)?;
    endpoint.set_default_client_config(client_config);

    let connection = endpoint.connect(server, AUTHORITY)?.await?;
    Ok((endpoint, connection))
}

async fn open_setup(connection: &Connection) -> Result<(SendStream, RecvStream), Box<dyn Error>> {
    let mut send = connection.open_uni().await?;
    send.write_all(&moqumoqu::control::encode_setup(b"/", AUTHORITY.as_bytes()))
        .await?;

    let mut recv = connection.accept_uni().await?;
    let _server_setup = read_message(&mut recv).await?;
    Ok((send, recv))
}

/// Reads one control message from a request stream.
async fn read_message(recv: &mut RecvStream) -> Result<ControlMessage, Box<dyn Error>> {
    let mut buffer = Vec::new();
    loop {
        if let Ok(message) = moqumoqu::control::parse_message(&buffer) {
            return Ok(ControlMessage {
                kind: message.kind,
                payload: message.payload.to_vec(),
            });
        }
        let mut chunk = [0u8; 512];
        match tokio::time::timeout(Duration::from_secs(60), recv.read(&mut chunk)).await {
            Ok(Ok(Some(n))) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            Ok(Ok(_)) => return Err("request stream closed".into()),
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => return Err("timed out waiting for a response".into()),
        }
    }
}

async fn publish(
    connection: &Connection,
    namespace: &str,
    track: &str,
    token: &[u8],
    lines: Vec<String>,
) -> Result<(), Box<dyn Error>> {
    let mut parameters = vec![moqumoqu::params::Entry {
        kind: moqumoqu::params::FORWARD,
        value: moqumoqu::params::Value::Uint8(1),
    }];
    moqumoqu::auth::add_bearer_parameter(&mut parameters, token)?;
    let request = moqumoqu::control::encode_publish_with_parameters(
        0,
        &[namespace.as_bytes()],
        track.as_bytes(),
        0,
        &parameters,
        &[],
    )?;
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(&request).await?;

    let response = read_message(&mut recv).await?;
    match response.kind {
        moqumoqu::control::REQUEST_OK => {}
        moqumoqu::control::REQUEST_ERROR => {
            let error = moqumoqu::control::parse_request_error(&response.payload)?;
            return Err(
                format!("PUBLISH rejected: code {:#x}, {}", error.code, error.reason).into(),
            );
        }
        kind => return Err(format!("PUBLISH rejected: unexpected response {kind:#x}").into()),
    }
    eprintln!("Published {namespace}/{track}");

    let serve_connection = connection.clone();
    tokio::spawn(async move {
        if let Err(error) = serve_requests(serve_connection).await {
            eprintln!("stopped serving requests: {error}");
        }
    });

    let mut group_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if lines.is_empty() {
        let mut stdin = BufReader::new(tokio::io::stdin()).lines();
        while let Some(line) = stdin.next_line().await? {
            send_text(connection, group_id, line.as_bytes()).await?;
            group_id += 1;
        }
    } else {
        for line in lines {
            send_text(connection, group_id, line.as_bytes()).await?;
            group_id += 1;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    Ok(())
}

/// Answers the relay's upstream SUBSCRIBE with REQUEST_OK and keeps the
/// request streams open so delivery continues.
async fn serve_requests(connection: Connection) -> Result<(), Box<dyn Error>> {
    loop {
        let (mut send, mut recv) = connection.accept_bi().await?;
        tokio::spawn(async move {
            let Ok(message) = read_message(&mut recv).await else {
                return;
            };
            if message.kind == moqumoqu::control::SUBSCRIBE {
                let _ = send
                    .write_all(&moqumoqu::control::encode_request_ok())
                    .await;
                // Hold the stream open; objects flow on separate uni streams.
                let mut buffer = [0u8; 64];
                while let Ok(Some(n)) = recv.read(&mut buffer).await {
                    if n == 0 {
                        break;
                    }
                }
            }
        });
    }
}

async fn send_text(
    connection: &Connection,
    group_id: u64,
    text: &[u8],
) -> Result<(), Box<dyn Error>> {
    let mut stream = connection.open_uni().await?;
    let mut bytes = moqumoqu::data::encode_subgroup_header(0, group_id, 128, true);
    bytes.extend_from_slice(&moqumoqu::data::encode_object(0, text));
    stream.write_all(&bytes).await?;
    stream.finish()?;
    eprintln!("sent group {group_id}: {}", String::from_utf8_lossy(text));
    Ok(())
}

async fn subscribe(
    connection: &Connection,
    namespace: &str,
    track: &str,
    token: &[u8],
    stats: bool,
) -> Result<(), Box<dyn Error>> {
    let mut parameters = moqumoqu::control::subscribe_parameters(
        moqumoqu::control::LocationFilter::NextObject,
        &[],
        0,
        0,
        None,
    )?;
    moqumoqu::auth::add_bearer_parameter(&mut parameters, token)?;
    let request = moqumoqu::control::encode_subscribe_with_parameters(
        0,
        &[namespace.as_bytes()],
        track.as_bytes(),
        &parameters,
    )?;
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(&request).await?;

    let response = read_message(&mut recv).await?;
    match response.kind {
        moqumoqu::control::SUBSCRIBE_OK => {
            let ok = moqumoqu::control::parse_subscribe_ok_full(&response.payload)?;
            eprintln!(
                "Subscribed {namespace}/{track} (track alias {}, {} parameters, {} properties)",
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
        kind => return Err(format!("unexpected response {kind:#x}").into()),
    }

    loop {
        let stream = connection.accept_uni().await?;
        tokio::spawn(async move {
            if let Err(error) = read_data_stream(stream, stats).await {
                eprintln!("data stream ended: {error}");
            }
        });
    }
}

async fn read_data_stream(mut stream: RecvStream, stats: bool) -> Result<(), Box<dyn Error>> {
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
                    if stats {
                        eprintln!("object: {} bytes", payload.len());
                    } else {
                        let mut out = std::io::stdout();
                        out.write_all(payload)?;
                        out.write_all(b"\n")?;
                        out.flush()?;
                    }
                }
                previous_object_id = Some(object.object_id);
                buffer.drain(..consumed);
            }
        }

        if eof {
            break;
        }

        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk).await? {
            Some(n) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            _ => eof = true,
        }
    }

    Ok(())
}
