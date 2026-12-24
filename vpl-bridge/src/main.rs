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
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{accept_async, tungstenite::Message as WsMessage};

const MAX_COMMAND_BYTES: usize = 1024;
const MAX_HTTP_HEADER_BYTES: usize = 8192;
const MAX_HTTP_BODY_BYTES: usize = MAX_COMMAND_BYTES + 64;
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Bridge {
    publisher: Mutex<Option<Arc<TrackPublisher>>>,
}

impl Bridge {
    fn set_publisher(&self, publisher: Option<Arc<TrackPublisher>>) {
        *self.publisher.lock().unwrap() = publisher;
    }

    fn is_connected(&self) -> bool {
        self.publisher.lock().unwrap().is_some()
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

fn extract_command_body(content_type: &str, body: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(body).map_err(|_| "body must be UTF-8".to_string())?;
    let trimmed = text.trim();
    if content_type.to_ascii_lowercase().contains("application/json")
        || trimmed.starts_with('{')
    {
        let value: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|error| format!("invalid JSON: {error}"))?;
        let command = value
            .get("command")
            .and_then(|value| value.as_str())
            .ok_or_else(|| "JSON body needs a string `command` field".to_string())?;
        return Ok(command.to_string());
    }
    Ok(text.to_string())
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> Result<(String, String, String, Vec<u8>), String> {
    use tokio::io::AsyncReadExt;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(position) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err("request headers too large".to_string());
        }
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| "request timeout".to_string())?
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("connection closed before headers".to_string());
        }
        buf.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().ok_or("missing request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?.to_string();
    let path = parts
        .next()
        .ok_or("missing path")?
        .split('?')
        .next()
        .unwrap_or("")
        .to_string();
    let mut content_length = 0usize;
    let mut content_type = String::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value
                .parse()
                .map_err(|_| "invalid content-length".to_string())?;
        } else if name.eq_ignore_ascii_case("content-type") {
            content_type = value.to_string();
        }
    }
    if content_length > MAX_HTTP_BODY_BYTES {
        return Err("request body too large".to_string());
    }
    while buf.len() < header_end + content_length {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| "request timeout".to_string())?
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("connection closed before body".to_string());
        }
        buf.extend_from_slice(&chunk[..read]);
    }
    let body = buf[header_end..header_end + content_length].to_vec();
    Ok((method, path, content_type, body))
}

async fn handle_http_request(
    method: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
    bridge: &Bridge,
) -> (u16, String) {
    match (method, path) {
        ("GET", "/") => (
            200,
            "Moqumoqu VPL bridge\nPOST /command with `text ...` or `clear`\n".to_string(),
        ),
        ("GET", "/health") => (200, "ok\n".to_string()),
        ("GET", "/status") => (
            200,
            if bridge.is_connected() {
                "connected\n".to_string()
            } else {
                "disconnected\n".to_string()
            },
        ),
        ("POST", "/command") => {
            let command = match extract_command_body(content_type, body) {
                Ok(command) => command,
                Err(error) => return (400, format!("error: {error}\n")),
            };
            match validate_command(&command) {
                Ok(command) => match bridge.publish(command.as_bytes()).await {
                    Ok(group) => (200, format!("ok group {group}: {command}\n")),
                    Err(error) => (503, format!("error: {error}\n")),
                },
                Err(error) => (400, format!("error: {error}\n")),
            }
        }
        _ => (404, "not found\n".to_string()),
    }
}

async fn handle_http_connection(
    stream: &mut TcpStream,
    bridge: &Bridge,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let (method, path, content_type, body) = read_http_request(stream).await?;
    let (status, response_body) =
        handle_http_request(&method, &path, &content_type, &body, bridge).await;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    log::info!("HTTP {method} {path} -> {status}: {}", response_body.trim());
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{response_body}",
        response_body.len()
    );
    stream
        .write_all(response.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    stream
        .shutdown()
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

async fn serve_http(bind: SocketAddr, bridge: Arc<Bridge>) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = TcpListener::bind(bind).await?;
    log::info!(
        "VPL bridge HTTP listening on http://{bind} (POST /command with `text ...` or `clear`)"
    );
    loop {
        let (mut stream, peer) = listener.accept().await?;
        let bridge = bridge.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_http_connection(&mut stream, &bridge).await {
                log::warn!("HTTP client {peer} error: {error}");
            }
        });
    }
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn usage() -> &'static str {
    "usage: vpl-bridge [--relay <host:port>] [--cert <der>] [--ws-bind <addr:port>] \
     [--http-bind <addr:port>] [--namespace <name>] [--track <name>]\n\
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
    let mut http_bind = "0.0.0.0:9002".to_string();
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
            "--http-bind" => {
                http_bind = args.next().ok_or("--http-bind needs a value")?;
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
    let http_bind: SocketAddr = http_bind.parse().map_err(|_| "invalid --http-bind")?;

    let config = RelayConfig {
        relay,
        cert_der,
        auth_token,
        namespace,
        track,
    };
    let bridge = Arc::new(Bridge::default());
    tokio::spawn(run_relay_loop(config, bridge.clone()));
    let http_bridge = bridge.clone();
    tokio::spawn(async move {
        if let Err(error) = serve_http(http_bind, http_bridge).await {
            log::error!("HTTP server stopped: {error}");
        }
    });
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

    #[test]
    fn parses_plain_and_json_command_bodies() {
        assert_eq!(
            extract_command_body("text/plain", b"text hello\n"),
            Ok("text hello\n".to_string())
        );
        assert_eq!(
            extract_command_body("application/json", br#"{"command":"clear"}"#),
            Ok("clear".to_string())
        );
        assert!(extract_command_body("application/json", br#"{"other":"clear"}"#).is_err());
        assert!(extract_command_body("text/plain", b"\xff").is_err());
    }

    #[tokio::test]
    async fn http_command_validates_and_reports_relay_state() {
        let bridge = Bridge::default();
        assert_eq!(handle_http_request("GET", "/health", "", b"", &bridge).await, (200, "ok\n".to_string()));
        assert_eq!(handle_http_request("GET", "/status", "", b"", &bridge).await, (200, "disconnected\n".to_string()));
        let (status, _) = handle_http_request("POST", "/command", "text/plain", b"unknown", &bridge).await;
        assert_eq!(status, 400);
        let (status, _) = handle_http_request("POST", "/command", "text/plain", b"text hello", &bridge).await;
        assert_eq!(status, 503);
    }
}
