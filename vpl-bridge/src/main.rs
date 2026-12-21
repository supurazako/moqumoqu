//! WebSocket -> MOQT bridge for the first VPL prototype.
//!
//! A browser (for example the Blockly page in `vpl-demo/`) connects over a
//! local WebSocket and sends simple line commands:
//!
//! - `text <message>`
//! - `clear`
//!
//! Each command is published as one MOQT object on a text track. A generic
//! M5Stack agent firmware subscribes to that track and renders the command.
//! This keeps the device free of a VPL runtime while reusing the existing
//! MOQT implementation.

use std::{
    collections::HashSet,
    error::Error,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::{SinkExt, StreamExt};
use moqumoqu::{auth, control, data, params};
use moqumoqu_client::{
    ClientProfile,
    connect::{ConnectOptions, connect},
    control::{read_message, read_message_wait},
    session::{ClientControl, exchange_setup},
};
use noq::Connection;
use tokio::{net::TcpListener, sync::Mutex};
use tokio_tungstenite::{accept_async, tungstenite::Message as WsMessage};

const MAX_COMMAND_BYTES: usize = 1024;

struct Publisher {
    namespace: Vec<u8>,
    track: Vec<u8>,
    aliases: Mutex<AliasState>,
}

#[derive(Default)]
struct AliasState {
    active: HashSet<u64>,
    next: u64,
    largest: Option<(u64, u64)>,
}

impl Publisher {
    fn new(namespace: &str, track: &str) -> Self {
        Self {
            namespace: namespace.as_bytes().to_vec(),
            track: track.as_bytes().to_vec(),
            aliases: Mutex::new(AliasState {
                next: 10,
                ..Default::default()
            }),
        }
    }

    async fn add_subscriber(&self) -> (u64, Option<(u64, u64)>) {
        let mut aliases = self.aliases.lock().await;
        let alias = aliases.next;
        aliases.next += 1;
        aliases.active.insert(alias);
        (alias, aliases.largest)
    }

    async fn remove_subscriber(&self, alias: u64) {
        self.aliases.lock().await.active.remove(&alias);
    }

    async fn largest(&self) -> Option<(u64, u64)> {
        self.aliases.lock().await.largest
    }

    async fn object_targets(&self, group_id: u64) -> Vec<u64> {
        let mut aliases = self.aliases.lock().await;
        aliases.largest = Some((group_id, 0));
        let mut targets: Vec<u64> = aliases.active.iter().copied().collect();
        targets.sort_unstable();
        if targets.is_empty() {
            // The PUBLISH alias also populates the relay cache when no
            // subscriber is attached yet.
            targets.push(1);
        }
        targets
    }
}

struct Bridge {
    connection: Connection,
    publisher: Arc<Publisher>,
    next_group: AtomicU64,
}

impl Bridge {
    async fn publish(&self, payload: &[u8]) -> Result<u64, String> {
        let group_id = self.next_group.fetch_add(1, Ordering::Relaxed);
        let targets = self.publisher.object_targets(group_id).await;
        for alias in targets {
            let mut stream = self
                .connection
                .open_uni()
                .await
                .map_err(|error| format!("open stream: {error}"))?;
            let mut bytes = data::encode_subgroup_header(alias, group_id, 128, true);
            bytes.extend_from_slice(&data::encode_object(0, payload));
            stream
                .write_all(&bytes)
                .await
                .map_err(|error| format!("write object: {error}"))?;
            stream
                .finish()
                .map_err(|error| format!("finish stream: {error}"))?;
        }
        Ok(group_id)
    }
}

fn validate_command(input: &str) -> Result<String, &'static str> {
    let line = input.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return Err("empty command");
    }
    if line.len() > MAX_COMMAND_BYTES {
        return Err("command too long");
    }
    if line == "clear" {
        return Ok(line.to_string());
    }
    if let Some(text) = line.strip_prefix("text ") {
        if text.is_empty() {
            return Err("text must not be empty");
        }
        if text
            .bytes()
            .any(|byte| byte == 0 || (byte < 0x20 && byte != b'\n') || byte == 0x7f)
        {
            return Err("text contains control characters");
        }
        return Ok(line.to_string());
    }
    Err("unknown command (expected `text ...` or `clear`)")
}

async fn publish_track(
    connection: &Connection,
    namespace: &str,
    track: &str,
    auth_token: &str,
) -> Result<
    (
        Publisher,
        (noq::SendStream, noq::RecvStream),
    ),
    Box<dyn Error + Send + Sync>,
> {
    let mut parameters = vec![params::Entry {
        kind: params::FORWARD,
        value: params::Value::Uint8(1),
    }];
    auth::add_bearer_parameter(&mut parameters, auth_token.as_bytes())?;
    let message = control::encode_publish_with_parameters(
        2,
        &[namespace.as_bytes()],
        track.as_bytes(),
        1,
        &parameters,
        &[],
    )?;
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(&message).await?;
    let response = read_message(&mut recv).await?;
    if response.kind != control::REQUEST_OK {
        let detail = if response.kind == control::REQUEST_ERROR {
            control::parse_request_error(&response.payload)
                .map(|error| format!("code {:#x} {}", error.code, error.reason))
                .unwrap_or_else(|_| "malformed REQUEST_ERROR".to_string())
        } else {
            format!("kind {:#x}", response.kind)
        };
        return Err(format!("PUBLISH rejected: {detail}").into());
    }
    Ok((Publisher::new(namespace, track), (send, recv)))
}

async fn serve_requests(
    connection: Connection,
    publisher: Arc<Publisher>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    loop {
        let (mut send, mut recv) = connection.accept_bi().await?;
        let publisher = publisher.clone();
        tokio::spawn(async move {
            let Ok(message) = read_message(&mut recv).await else {
                return;
            };
            match message.kind {
                control::SUBSCRIBE => {
                    let request = match control::parse_track_status(&message.payload) {
                        Ok(request) => request,
                        Err(error) => {
                            let _ = send
                                .write_all(&control::encode_request_error(
                                    control::request_error_code::MALFORMED_TRACK,
                                    0,
                                    b"malformed SUBSCRIBE",
                                ))
                                .await;
                            log::warn!("malformed SUBSCRIBE from relay: {error}");
                            return;
                        }
                    };
                    if request.namespace != vec![publisher.namespace.clone()]
                        || request.track != publisher.track
                    {
                        let _ = send
                            .write_all(&control::encode_request_error(
                                control::request_error_code::DOES_NOT_EXIST,
                                0,
                                b"track not found",
                            ))
                            .await;
                        return;
                    }
                    let (alias, largest) = publisher.add_subscriber().await;
                    if send
                        .write_all(&control::encode_subscribe_ok_with_largest(alias, largest))
                        .await
                        .is_err()
                    {
                        publisher.remove_subscriber(alias).await;
                        return;
                    }
                    log::info!("relay subscribed from bridge alias {alias}");
                    loop {
                        match read_message_wait(&mut recv).await {
                            Ok(update) if update.kind == control::REQUEST_UPDATE => {
                                let largest = publisher.largest().await;
                                if send
                                    .write_all(&control::encode_request_ok_largest(largest))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Ok(_) => {}
                            Err(_) => break,
                        }
                    }
                    publisher.remove_subscriber(alias).await;
                }
                control::TRACK_STATUS => {
                    let largest = publisher.largest().await;
                    let _ = send
                        .write_all(&control::encode_request_ok_largest(largest))
                        .await;
                }
                control::FETCH => {
                    let _ = send
                        .write_all(&control::encode_request_error(
                            control::request_error_code::NOT_SUPPORTED,
                            0,
                            b"FETCH is not supported by the VPL bridge",
                        ))
                        .await;
                }
                kind if control::is_request(kind) => {
                    let _ = send
                        .write_all(&control::encode_request_error(
                            control::request_error_code::NOT_SUPPORTED,
                            0,
                            b"not supported",
                        ))
                        .await;
                }
                _ => {}
            }
        });
    }
}

async fn serve_websocket(
    bind: SocketAddr,
    bridge: Arc<Bridge>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = TcpListener::bind(bind).await?;
    log::info!("VPL bridge WebSocket listening on ws://{bind}");
    loop {
        let (stream, peer) = listener.accept().await?;
        let bridge = bridge.clone();
        tokio::spawn(async move {
            log::info!("WebSocket client connected: {peer}");
            let ws = match accept_async(stream).await {
                Ok(ws) => ws,
                Err(error) => {
                    log::warn!("WebSocket handshake from {peer} failed: {error}");
                    return;
                }
            };
            let (mut tx, mut rx) = ws.split();
            while let Some(frame) = rx.next().await {
                let text = match frame {
                    Ok(WsMessage::Text(text)) => text,
                    Ok(WsMessage::Close(_)) | Err(_) => break,
                    Ok(_) => continue,
                };
                let response = match validate_command(text.as_str()) {
                    Ok(command) => match bridge.publish(command.as_bytes()).await {
                        Ok(group) => format!("ok group {group}: {command}"),
                        Err(error) => format!("error: {error}"),
                    },
                    Err(error) => format!("error: {error}"),
                };
                log::info!("{response}");
                if tx.send(WsMessage::Text(response.into())).await.is_err() {
                    break;
                }
            }
            log::info!("WebSocket client disconnected: {peer}");
        });
    }
}

async fn connect_relay(
    relay: SocketAddr,
    cert_der: &[u8],
    auth_token: &str,
) -> Result<(noq::Endpoint, Connection, ClientControl), Box<dyn Error + Send + Sync>> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut transport = noq::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(4u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(16_384u32.into())
        .receive_window(32_768u32.into())
        .send_window(32_768);
    let profile = if auth_token.is_empty() {
        ClientProfile::local_pinned(cert_der)
    } else {
        ClientProfile::managed(cert_der, auth_token.as_bytes())
    };
    let (endpoint, connection) = connect(ConnectOptions {
        server_addr: relay,
        server_name: "localhost",
        profile,
        provider,
        transport,
        handshake_timeout: Duration::from_secs(10),
    })
    .await?;
    let authority = relay.to_string();
    let setup = control::encode_setup(b"/", authority.as_bytes());
    let control = exchange_setup(&connection, &setup).await?;
    Ok((endpoint, connection, control))
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn usage() -> &'static str {
    "usage: vpl-bridge [--relay <host:port>] [--cert <der>] [--ws-bind <addr:port>] \
     [--namespace <name>] [--track <name>]\n\
     env fallbacks: QUIC_SERVER_ADDR, QUIC_SERVER_CERT_PATH, QUIC_AUTH_TOKEN"
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    env_logger::init();

    let mut relay = env_value("QUIC_SERVER_ADDR");
    let mut cert = env_value("QUIC_SERVER_CERT_PATH");
    let mut ws_bind = "127.0.0.1:9001".to_string();
    let mut namespace = "moqumoqu".to_string();
    let mut track = "vpl".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--relay" => relay = args.next(),
            "--cert" => cert = args.next(),
            "--ws-bind" => {
                ws_bind = args.next().ok_or("--ws-bind needs a value")?;
            }
            "--namespace" => {
                namespace = args.next().ok_or("--namespace needs a value")?;
            }
            "--track" => {
                track = args.next().ok_or("--track needs a value")?;
            }
            "--help" | "-h" => {
                eprintln!("{}", usage());
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}\n{}", usage()).into()),
        }
    }
    let relay: SocketAddr = relay
        .ok_or("--relay <host:port> or QUIC_SERVER_ADDR is required")?
        .parse()
        .map_err(|_| "--relay must be a socket address")?;
    let cert_path = cert.ok_or("--cert <der> or QUIC_SERVER_CERT_PATH is required")?;
    let cert_der = std::fs::read(&cert_path)?;
    let auth_token = env_value("QUIC_AUTH_TOKEN").unwrap_or_default();
    moqumoqu_provision::validate_auth_token(&auth_token)?;
    let ws_bind: SocketAddr = ws_bind.parse().map_err(|_| "invalid --ws-bind")?;

    let (_endpoint, connection, control) = connect_relay(relay, &cert_der, &auth_token).await?;
    let _control_send = control.send;
    let _control_recv = control.recv;
    let (publisher, _publish_streams) =
        publish_track(&connection, &namespace, &track, &auth_token).await?;
    let publisher = Arc::new(publisher);
    let serve_connection = connection.clone();
    let serve_publisher = publisher.clone();
    tokio::spawn(async move {
        if let Err(error) = serve_requests(serve_connection, serve_publisher).await {
            log::warn!("relay request handler ended: {error}");
        }
    });
    let start_group = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(1);
    let bridge = Arc::new(Bridge {
        connection,
        publisher,
        next_group: AtomicU64::new(start_group),
    });
    log::info!(
        "publishing MOQT {namespace}/{track} to {relay} (auth token {})",
        if auth_token.is_empty() { "unset" } else { "set" }
    );
    serve_websocket(ws_bind, bridge).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_vpl_commands() {
        assert_eq!(validate_command("clear"), Ok("clear".to_string()));
        assert_eq!(
            validate_command("text Hello M5Stack\r\n"),
            Ok("text Hello M5Stack".to_string())
        );
        assert_eq!(
            validate_command("text line one\nline two"),
            Ok("text line one\nline two".to_string())
        );
        assert!(validate_command("").is_err());
        assert!(validate_command("text ").is_err());
        assert!(validate_command("unknown").is_err());
        assert!(validate_command("text bad\x01").is_err());
        assert!(validate_command(&format!("text {}", "x".repeat(MAX_COMMAND_BYTES))).is_err());
    }
}
