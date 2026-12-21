//! WebSocket -> MOQT bridge for the first VPL prototype.
//!
//! A browser (for example the Blockly page in `vpl-demo/`) connects over a
//! local WebSocket and sends simple line commands:
//!
//! - `text <message>`
//! - `clear`
//!
//! Each command is published as one MOQT object on a text track using the
//! high-level `Session` / `TrackPublisher` API. A generic M5Stack agent
//! firmware subscribes to that track and renders the command. The relay
//! session is recreated automatically if the relay disconnects.

use std::{
    error::Error,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use moqumoqu_client::{
    connect::ConnectOptions,
    session::{Session, TrackPublisher},
    ClientProfile,
};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message as WsMessage};

const MAX_COMMAND_BYTES: usize = 1024;
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Bridge {
    publisher: Mutex<Option<Arc<TrackPublisher>>>,
}

impl Bridge {
    fn set_publisher(&self, publisher: Option<Arc<TrackPublisher>>) {
        *self.publisher.lock().unwrap() = publisher;
    }

    fn clear_publisher(&self, publisher: &Arc<TrackPublisher>) {
        let mut current = self.publisher.lock().unwrap();
        if current
            .as_ref()
            .is_some_and(|value| Arc::ptr_eq(value, publisher))
        {
            *current = None;
        }
    }

    async fn publish(&self, payload: &[u8]) -> Result<u64, String> {
        let publisher = self
            .publisher
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "relay not connected".to_string())?;
        publisher
            .publish_object(payload)
            .await
            .map_err(|error| error.to_string())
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

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn usage() -> &'static str {
    "usage: vpl-bridge [--relay <host:port>] [--cert <der>] [--ws-bind <addr:port>] \
     [--namespace <name>] [--track <name>]\n\
     env fallbacks: QUIC_SERVER_ADDR, QUIC_SERVER_CERT_PATH, QUIC_AUTH_TOKEN"
}

struct RelayConfig {
    relay: SocketAddr,
    cert_der: Vec<u8>,
    auth_token: String,
    namespace: String,
    track: String,
}

async fn connect_publisher(
    config: &RelayConfig,
) -> Result<(Session, TrackPublisher), Box<dyn Error + Send + Sync>> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut transport = noq::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(4u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window(16_384u32.into())
        .receive_window(32_768u32.into())
        .send_window(32_768);
    let profile = if config.auth_token.is_empty() {
        ClientProfile::local_pinned(&config.cert_der)
    } else {
        ClientProfile::managed(&config.cert_der, config.auth_token.as_bytes())
    };
    let session = Session::connect(ConnectOptions {
        server_addr: config.relay,
        server_name: "localhost",
        profile,
        provider,
        transport,
        handshake_timeout: Duration::from_secs(10),
    })
    .await?;
    let publisher = session
        .publish_track(&[config.namespace.as_bytes()], config.track.as_bytes())
        .await?;
    Ok((session, publisher))
}

async fn run_relay_loop(config: RelayConfig, bridge: Arc<Bridge>) {
    loop {
        match connect_publisher(&config).await {
            Ok((session, publisher)) => {
                log::info!(
                    "publishing MOQT {}/{} to {} (auth token {})",
                    config.namespace,
                    config.track,
                    config.relay,
                    if config.auth_token.is_empty() {
                        "unset"
                    } else {
                        "set"
                    }
                );
                let publisher = Arc::new(publisher);
                bridge.set_publisher(Some(publisher.clone()));
                let reason = session.wait_disconnected().await;
                bridge.clear_publisher(&publisher);
                log::warn!("relay session ended: {reason}; reconnecting");
                drop(publisher);
                drop(session);
            }
            Err(error) => {
                log::warn!("relay connect failed: {error}; retrying");
            }
        }
        tokio::time::sleep(RECONNECT_DELAY).await;
    }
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

    let config = RelayConfig {
        relay,
        cert_der,
        auth_token,
        namespace,
        track,
    };
    let bridge = Arc::new(Bridge::default());
    tokio::spawn(run_relay_loop(config, bridge.clone()));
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

    #[tokio::test]
    async fn reports_missing_relay_connection() {
        let bridge = Bridge::default();
        assert_eq!(
            bridge.publish(b"text hello").await,
            Err("relay not connected".to_string())
        );
    }
}
