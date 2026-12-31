//! WebSocket -> MOQT bridge for the first VPL prototype.
//!
//! A browser (for example the Blockly page in `examples/vpl-demo/`) connects over a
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
    collections::{HashMap, VecDeque},
    error::Error,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use moqumoqu_client::{
    ClientProfile,
    connect::ConnectOptions,
    session::{Session, TrackPublisher},
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        Message as WsMessage,
        handshake::server::{Request, Response},
        http::StatusCode,
    },
};

const MAX_COMMAND_BYTES: usize = 1024;
const MAX_PUBLISH_BYTES: usize = 4096;
const MAX_HTTP_HEADER_BYTES: usize = 8192;
const MAX_HTTP_BODY_BYTES: usize = MAX_PUBLISH_BYTES + 512;
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Target {
    namespace: String,
    track: String,
}

impl Target {
    fn new(namespace: impl Into<String>, track: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            track: track.into(),
        }
    }
}

struct TrackSubscription {
    queue: Arc<Mutex<VecDeque<Vec<u8>>>>,
    broadcast: broadcast::Sender<Vec<u8>>,
}

struct BridgeState {
    session: Option<Arc<Session>>,
    publishers: HashMap<Target, Arc<TrackPublisher>>,
    subscriptions: HashMap<Target, TrackSubscription>,
}

struct Bridge {
    default_target: Target,
    event_target: Target,
    state: AsyncMutex<BridgeState>,
    events: broadcast::Sender<String>,
    token: Option<String>,
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new(
            Target::new("moqumoqu", "vpl"),
            Target::new("moqumoqu", "vpl-events"),
            None,
        )
    }
}

impl Bridge {
    fn new(default_target: Target, event_target: Target, token: Option<String>) -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            default_target,
            event_target,
            state: AsyncMutex::new(BridgeState {
                session: None,
                publishers: HashMap::new(),
                subscriptions: HashMap::new(),
            }),
            events,
            token,
        }
    }

    fn token_matches(&self, provided: Option<&str>) -> bool {
        match self.token.as_deref() {
            None => true,
            Some(expected) => provided
                .is_some_and(|token| constant_time_eq(token.as_bytes(), expected.as_bytes())),
        }
    }

    fn header_authorized(&self, header: Option<&str>) -> bool {
        if self.token.is_none() {
            return true;
        }
        let Some(header) = header else {
            return false;
        };
        let mut parts = header.splitn(2, ' ');
        let scheme = parts.next().unwrap_or("");
        let token = parts.next().unwrap_or("").trim();
        scheme.eq_ignore_ascii_case("bearer") && self.token_matches(Some(token))
    }

    fn subscribe_events(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }

    fn send_event(&self, name: &str, value: Option<&str>) -> (String, usize) {
        let message = match value {
            Some(value) => format!("event:{name}={value}"),
            None => format!("event:{name}"),
        };
        let delivered = self.events.send(message.clone()).unwrap_or(0);
        (message, delivered)
    }

    async fn set_session(&self, session: Arc<Session>) -> Result<(), String> {
        let mut publishers = HashMap::new();
        for target in [&self.default_target, &self.event_target] {
            if publishers.contains_key(target) {
                continue;
            }
            let namespace = [target.namespace.as_bytes()];
            let publisher = session
                .publish_track(&namespace, target.track.as_bytes())
                .await
                .map_err(|error| error.to_string())?;
            publishers.insert(target.clone(), Arc::new(publisher));
        }
        let mut state = self.state.lock().await;
        state.session = Some(session);
        state.publishers = publishers;
        state.subscriptions.clear();
        Ok(())
    }

    async fn clear_session(&self) {
        let mut state = self.state.lock().await;
        state.session = None;
        state.publishers.clear();
        state.subscriptions.clear();
    }

    async fn is_connected(&self) -> bool {
        self.state.lock().await.session.is_some()
    }

    async fn publisher_for(&self, target: &Target) -> Result<Arc<TrackPublisher>, String> {
        let mut state = self.state.lock().await;
        if let Some(publisher) = state.publishers.get(target) {
            return Ok(publisher.clone());
        }
        let session = state
            .session
            .clone()
            .ok_or_else(|| "relay not connected".to_string())?;
        let namespace = [target.namespace.as_bytes()];
        let publisher = session
            .publish_track(&namespace, target.track.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        let publisher = Arc::new(publisher);
        state.publishers.insert(target.clone(), publisher.clone());
        Ok(publisher)
    }

    async fn publish_to(&self, target: &Target, payload: &[u8]) -> Result<u64, String> {
        let publisher = self.publisher_for(target).await?;
        publisher
            .publish_object(payload)
            .await
            .map_err(|error| error.to_string())
    }

    async fn publish(&self, payload: &[u8]) -> Result<u64, String> {
        let target = self.default_target.clone();
        self.publish_to(&target, payload).await
    }

    async fn publish_event(&self, message: &str) -> Result<u64, String> {
        self.publish_to(&self.event_target, message.as_bytes())
            .await
    }

    async fn subscribe_broadcast(
        &self,
        target: &Target,
    ) -> Result<broadcast::Receiver<Vec<u8>>, String> {
        let mut state = self.state.lock().await;
        if let Some(subscription) = state.subscriptions.get(target) {
            return Ok(subscription.broadcast.subscribe());
        }
        let session = state
            .session
            .clone()
            .ok_or_else(|| "relay not connected".to_string())?;
        let namespace = [target.namespace.as_bytes()];
        let mut subscription = session
            .subscribe(&namespace, target.track.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let (broadcast, _) = broadcast::channel(64);
        let broadcast_for_task = broadcast.clone();
        state.subscriptions.insert(
            target.clone(),
            TrackSubscription {
                queue: queue.clone(),
                broadcast: broadcast.clone(),
            },
        );
        tokio::spawn(async move {
            while let Ok(object) = subscription.next_object().await {
                {
                    let mut queue = queue.lock().unwrap();
                    if queue.len() >= 32 {
                        queue.pop_front();
                    }
                    queue.push_back(object.payload.clone());
                }
                let _ = broadcast_for_task.send(object.payload);
            }
        });
        Ok(broadcast.subscribe())
    }

    async fn subscribe_to(&self, target: &Target) -> Result<(), String> {
        self.subscribe_broadcast(target).await.map(|_| ())
    }

    async fn poll_from(&self, target: &Target) -> Result<Vec<Vec<u8>>, String> {
        let queue = {
            let state = self.state.lock().await;
            state
                .subscriptions
                .get(target)
                .map(|subscription| subscription.queue.clone())
                .ok_or_else(|| "not subscribed".to_string())?
        };
        let mut queue = queue.lock().unwrap();
        Ok(queue.drain(..).collect())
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

fn validate_name(field: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if value.len() > 255 {
        return Err(format!("{field} is too long"));
    }
    if value
        .bytes()
        .any(|byte| byte == 0 || byte < 0x20 || byte == 0x7f)
    {
        return Err(format!("{field} contains control characters"));
    }
    Ok(())
}

fn validate_event_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("event must not be empty".to_string());
    }
    if name.len() > 64 {
        return Err("event is too long".to_string());
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err("event must use letters, digits, `_`, `-`, or `.`".to_string());
    }
    Ok(())
}

fn validate_event_value(value: &str) -> Result<(), String> {
    if value.len() > 256 {
        return Err("event value is too long".to_string());
    }
    if value.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err("event value contains control characters".to_string());
    }
    Ok(())
}

fn parse_json_object(body: &[u8]) -> Result<serde_json::Value, String> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|error| format!("invalid JSON: {error}"))?;
    if !value.is_object() {
        return Err("JSON body must be an object".to_string());
    }
    Ok(value)
}

fn string_field(value: &serde_json::Value, name: &str, default: &str) -> Result<String, String> {
    match value.get(name) {
        None => Ok(default.to_string()),
        Some(serde_json::Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{name} must be a string")),
    }
}

fn target_from_json(value: &serde_json::Value, default: &Target) -> Result<Target, String> {
    let namespace = string_field(value, "namespace", &default.namespace)?;
    let track = string_field(value, "track", &default.track)?;
    validate_name("namespace", &namespace)?;
    validate_name("track", &track)?;
    Ok(Target::new(namespace, track))
}

fn json_error(error: impl Into<String>) -> String {
    serde_json::json!({"ok": false, "error": error.into()}).to_string()
}

fn ws_error(error: impl Into<String>) -> String {
    serde_json::json!({"type": "error", "ok": false, "error": error.into()}).to_string()
}

#[derive(Debug, PartialEq, Eq)]
enum WsJsonCommand {
    Publish { target: Target, text: String },
    Subscribe { target: Target },
    Unsubscribe { target: Target },
}

fn parse_ws_json_command(
    value: &serde_json::Value,
    default: &Target,
) -> Result<WsJsonCommand, String> {
    if !value.is_object() {
        return Err("message must be a JSON object".to_string());
    }
    let message_type = value
        .get("type")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "JSON message needs a string `type` field".to_string())?;
    let target = target_from_json(value, default)?;
    match message_type {
        "publish" => {
            let text = value
                .get("text")
                .and_then(|value| value.as_str())
                .ok_or_else(|| "publish needs a string `text` field".to_string())?;
            if text.len() > MAX_PUBLISH_BYTES {
                return Err("text is too long".to_string());
            }
            Ok(WsJsonCommand::Publish {
                target,
                text: text.to_string(),
            })
        }
        "subscribe" => Ok(WsJsonCommand::Subscribe { target }),
        "unsubscribe" => Ok(WsJsonCommand::Unsubscribe { target }),
        other => Err(format!("unknown message type: {other}")),
    }
}

async fn handle_ws_json_command(
    value: serde_json::Value,
    bridge: &Bridge,
    forwarders: &mut HashMap<Target, tokio::task::JoinHandle<()>>,
    out_tx: &mpsc::UnboundedSender<String>,
) {
    let command = match parse_ws_json_command(&value, &bridge.default_target) {
        Ok(command) => command,
        Err(error) => {
            let _ = out_tx.send(ws_error(error));
            return;
        }
    };
    match command {
        WsJsonCommand::Publish { target, text } => {
            let response = match bridge.publish_to(&target, text.as_bytes()).await {
                Ok(group) => serde_json::json!({
                    "type": "ack",
                    "action": "publish",
                    "namespace": target.namespace,
                    "track": target.track,
                    "group": group,
                    "bytes": text.len(),
                })
                .to_string(),
                Err(error) => ws_error(error),
            };
            let _ = out_tx.send(response);
        }
        WsJsonCommand::Subscribe { target } => {
            if !forwarders.contains_key(&target) {
                match bridge.subscribe_broadcast(&target).await {
                    Ok(mut receiver) => {
                        let out = out_tx.clone();
                        let forward_target = target.clone();
                        let handle = tokio::spawn(async move {
                            loop {
                                match receiver.recv().await {
                                    Ok(payload) => {
                                        let message = serde_json::json!({
                                            "type": "message",
                                            "namespace": forward_target.namespace,
                                            "track": forward_target.track,
                                            "text": String::from_utf8_lossy(&payload).to_string(),
                                        })
                                        .to_string();
                                        if out.send(message).is_err() {
                                            break;
                                        }
                                    }
                                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                    Err(broadcast::error::RecvError::Closed) => {
                                        let _ = out.send(
                                            serde_json::json!({
                                                "type": "subscription_closed",
                                                "namespace": forward_target.namespace,
                                                "track": forward_target.track,
                                            })
                                            .to_string(),
                                        );
                                        break;
                                    }
                                }
                            }
                        });
                        forwarders.insert(target.clone(), handle);
                    }
                    Err(error) => {
                        let _ = out_tx.send(ws_error(error));
                        return;
                    }
                }
            }
            let _ = out_tx.send(
                serde_json::json!({
                    "type": "ack",
                    "action": "subscribe",
                    "namespace": target.namespace,
                    "track": target.track,
                })
                .to_string(),
            );
        }
        WsJsonCommand::Unsubscribe { target } => {
            if let Some(handle) = forwarders.remove(&target) {
                handle.abort();
            }
            let _ = out_tx.send(
                serde_json::json!({
                    "type": "ack",
                    "action": "unsubscribe",
                    "namespace": target.namespace,
                    "track": target.track,
                })
                .to_string(),
            );
        }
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
            let ws = match accept_hdr_async(stream, |request: &Request, response: Response| {
                let token = query_param(request.uri().query(), "token");
                if bridge.token_matches(token.as_deref()) {
                    Ok(response)
                } else {
                    Err(tokio_tungstenite::tungstenite::http::Response::builder()
                        .status(StatusCode::UNAUTHORIZED)
                        .body(Some("unauthorized".to_string()))
                        .expect("valid unauthorized response"))
                }
            })
            .await
            {
                Ok(ws) => ws,
                Err(error) => {
                    log::warn!("WebSocket handshake from {peer} failed: {error}");
                    return;
                }
            };
            let (mut tx, mut rx) = ws.split();
            let mut events = bridge.subscribe_events();
            let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
            let mut forwarders: HashMap<Target, tokio::task::JoinHandle<()>> = HashMap::new();
            loop {
                tokio::select! {
                    frame = rx.next() => {
                        let Some(frame) = frame else {
                            break;
                        };
                        let text = match frame {
                            Ok(WsMessage::Text(text)) => text,
                            Ok(WsMessage::Close(_)) | Err(_) => break,
                            Ok(_) => continue,
                        };
                        if text.trim_start().starts_with('{') {
                            match serde_json::from_str::<serde_json::Value>(&text) {
                                Ok(value) => {
                                    handle_ws_json_command(value, &bridge, &mut forwarders, &out_tx).await;
                                }
                                Err(error) => {
                                    let _ = out_tx.send(ws_error(format!("invalid JSON: {error}")));
                                }
                            }
                            continue;
                        }
                        let response = match validate_command(text.as_str()) {
                            Ok(command) => match bridge.publish(command.as_bytes()).await {
                                Ok(group) => format!("ok group {group}: {command}"),
                                Err(error) => format!("error: {error}"),
                            },
                            Err(error) => format!("error: {error}"),
                        };
                        log::info!("{response}");
                        if out_tx.send(response).is_err() {
                            break;
                        }
                    }
                    event = events.recv() => {
                        match event {
                            Ok(text) => {
                                if out_tx.send(text).is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    out = out_rx.recv() => {
                        let Some(text) = out else {
                            break;
                        };
                        if tx.send(WsMessage::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
            }
            for (_, handle) in forwarders {
                handle.abort();
            }
            log::info!("WebSocket client disconnected: {peer}");
        });
    }
}

fn extract_command_body(content_type: &str, body: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(body).map_err(|_| "body must be UTF-8".to_string())?;
    let trimmed = text.trim();
    if content_type
        .to_ascii_lowercase()
        .contains("application/json")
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

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(query: Option<&str>, key: &str) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name == key {
            return Some(percent_decode(value));
        }
    }
    None
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> Result<(String, String, String, Option<String>, Vec<u8>), String> {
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
    let mut authorization = None;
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
        } else if name.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.to_string());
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
    Ok((method, path, content_type, authorization, body))
}

async fn handle_http_request(
    method: &str,
    path: &str,
    content_type: &str,
    authorization: Option<&str>,
    body: &[u8],
    bridge: &Bridge,
) -> (u16, &'static str, String) {
    const TEXT: &str = "text/plain; charset=utf-8";
    const JSON: &str = "application/json";
    if !bridge.header_authorized(authorization) {
        return (401, TEXT, "error: unauthorized\n".to_string());
    }
    match (method, path) {
        ("GET", "/") => (
            200,
            TEXT,
            "Moqumoqu VPL/MOQT bridge\nPOST /command, /publish, /subscribe, /poll, /event\n"
                .to_string(),
        ),
        ("GET", "/health") => (200, TEXT, "ok\n".to_string()),
        ("GET", "/status") => (
            200,
            TEXT,
            if bridge.is_connected().await {
                "connected\n".to_string()
            } else {
                "disconnected\n".to_string()
            },
        ),
        ("POST", "/command") => {
            let command = match extract_command_body(content_type, body) {
                Ok(command) => command,
                Err(error) => return (400, TEXT, format!("error: {error}\n")),
            };
            match validate_command(&command) {
                Ok(command) => match bridge.publish(command.as_bytes()).await {
                    Ok(group) => (200, TEXT, format!("ok group {group}: {command}\n")),
                    Err(error) => (503, TEXT, format!("error: {error}\n")),
                },
                Err(error) => (400, TEXT, format!("error: {error}\n")),
            }
        }
        ("POST", "/event") => {
            let value = match parse_json_object(body) {
                Ok(value) => value,
                Err(error) => return (400, JSON, json_error(error)),
            };
            let name = match value.get("name") {
                Some(serde_json::Value::String(name)) => name,
                _ => {
                    return (
                        400,
                        JSON,
                        json_error("JSON body needs a string `name` field"),
                    );
                }
            };
            if let Err(error) = validate_event_name(name) {
                return (400, JSON, json_error(error));
            }
            let value = match value.get("value") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(value)) => Some(value.clone()),
                Some(serde_json::Value::Number(value)) => Some(value.to_string()),
                Some(serde_json::Value::Bool(value)) => Some(value.to_string()),
                Some(_) => {
                    return (
                        400,
                        JSON,
                        json_error("`value` must be a string, number, or boolean"),
                    );
                }
            };
            if let Some(value) = value.as_deref() {
                if let Err(error) = validate_event_value(value) {
                    return (400, JSON, json_error(error));
                }
            }
            let (message, delivered) = bridge.send_event(name, value.as_deref());
            match bridge.publish_event(&message).await {
                Ok(group) => (
                    200,
                    JSON,
                    serde_json::json!({
                        "ok": true,
                        "name": name,
                        "value": value,
                        "event": message,
                        "delivered": delivered,
                        "group": group,
                        "namespace": bridge.event_target.namespace,
                        "track": bridge.event_target.track,
                    })
                    .to_string(),
                ),
                Err(error) => (
                    503,
                    JSON,
                    serde_json::json!({
                        "ok": false,
                        "name": name,
                        "value": value,
                        "event": message,
                        "delivered": delivered,
                        "error": error,
                    })
                    .to_string(),
                ),
            }
        }
        ("POST", "/publish") => {
            let value = match parse_json_object(body) {
                Ok(value) => value,
                Err(error) => return (400, JSON, json_error(error)),
            };
            let target = match target_from_json(&value, &bridge.default_target) {
                Ok(target) => target,
                Err(error) => return (400, JSON, json_error(error)),
            };
            let text = match value.get("text") {
                Some(serde_json::Value::String(text)) => text,
                _ => {
                    return (
                        400,
                        JSON,
                        json_error("JSON body needs a string `text` field"),
                    );
                }
            };
            if text.len() > MAX_PUBLISH_BYTES {
                return (400, JSON, json_error("text is too long"));
            }
            match bridge.publish_to(&target, text.as_bytes()).await {
                Ok(group) => (
                    200,
                    JSON,
                    serde_json::json!({
                        "ok": true,
                        "group": group,
                        "namespace": target.namespace,
                        "track": target.track,
                        "bytes": text.len(),
                    })
                    .to_string(),
                ),
                Err(error) => (503, JSON, json_error(error)),
            }
        }
        ("POST", "/subscribe") => {
            let value = match parse_json_object(body) {
                Ok(value) => value,
                Err(error) => return (400, JSON, json_error(error)),
            };
            let target = match target_from_json(&value, &bridge.default_target) {
                Ok(target) => target,
                Err(error) => return (400, JSON, json_error(error)),
            };
            match bridge.subscribe_to(&target).await {
                Ok(()) => (
                    200,
                    JSON,
                    serde_json::json!({
                        "ok": true,
                        "namespace": target.namespace,
                        "track": target.track,
                    })
                    .to_string(),
                ),
                Err(error) => (503, JSON, json_error(error)),
            }
        }
        ("POST", "/poll") => {
            let value = match parse_json_object(body) {
                Ok(value) => value,
                Err(error) => return (400, JSON, json_error(error)),
            };
            let target = match target_from_json(&value, &bridge.default_target) {
                Ok(target) => target,
                Err(error) => return (400, JSON, json_error(error)),
            };
            match bridge.poll_from(&target).await {
                Ok(messages) => {
                    let messages: Vec<String> = messages
                        .iter()
                        .map(|payload| String::from_utf8_lossy(payload).to_string())
                        .collect();
                    (
                        200,
                        JSON,
                        serde_json::json!({"ok": true, "messages": messages}).to_string(),
                    )
                }
                Err(error) => (503, JSON, json_error(error)),
            }
        }
        _ => (404, TEXT, "not found\n".to_string()),
    }
}

async fn handle_http_connection(stream: &mut TcpStream, bridge: &Bridge) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let (method, path, content_type, authorization, body) = read_http_request(stream).await?;
    let (status, response_type, response_body) = handle_http_request(
        &method,
        &path,
        &content_type,
        authorization.as_deref(),
        &body,
        bridge,
    )
    .await;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    log::info!("HTTP {method} {path} -> {status}: {}", response_body.trim());
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {response_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{response_body}",
        response_body.len()
    );
    stream
        .write_all(response.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    stream.shutdown().await.map_err(|error| error.to_string())?;
    Ok(())
}

async fn serve_http(
    bind: SocketAddr,
    bridge: Arc<Bridge>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = TcpListener::bind(bind).await?;
    log::info!(
        "VPL bridge HTTP listening on http://{bind} (POST /command, /publish, /subscribe, /poll)"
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
     [--http-bind <addr:port>] [--namespace <name>] [--track <name>] \
     [--event-track <name>] [--token <token>]\n\
     env fallbacks: QUIC_SERVER_ADDR, QUIC_SERVER_CERT_PATH, QUIC_AUTH_TOKEN, VPL_BRIDGE_TOKEN"
}

struct RelayConfig {
    relay: SocketAddr,
    cert_der: Vec<u8>,
    auth_token: String,
    namespace: String,
    track: String,
    event_track: String,
}

async fn connect_session(config: &RelayConfig) -> Result<Session, Box<dyn Error + Send + Sync>> {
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
    Ok(session)
}

async fn run_relay_loop(config: RelayConfig, bridge: Arc<Bridge>) {
    loop {
        match connect_session(&config).await {
            Ok(session) => {
                let session = Arc::new(session);
                if let Err(error) = bridge.set_session(session.clone()).await {
                    log::warn!("relay session setup failed: {error}; retrying");
                } else {
                    log::info!(
                        "MOQT bridge connected to {} (tracks {}/{} and {}/{}, auth token {})",
                        config.relay,
                        config.namespace,
                        config.track,
                        config.namespace,
                        config.event_track,
                        if config.auth_token.is_empty() {
                            "unset"
                        } else {
                            "set"
                        }
                    );
                    let reason = session.wait_disconnected().await;
                    bridge.clear_session().await;
                    log::warn!("relay session ended: {reason}; reconnecting");
                }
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
    let mut event_track = "vpl-events".to_string();
    let mut token = env_value("VPL_BRIDGE_TOKEN");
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
            "--event-track" => {
                event_track = args.next().ok_or("--event-track needs a value")?;
            }
            "--token" => {
                token = args.next().or_else(|| {
                    eprintln!("--token needs a value");
                    std::process::exit(2);
                });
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
    let token = token.filter(|value| !value.is_empty());
    if let Some(token) = token.as_deref() {
        moqumoqu_provision::validate_auth_token(token)?;
    }
    let ws_bind: SocketAddr = ws_bind.parse().map_err(|_| "invalid --ws-bind")?;
    let http_bind: SocketAddr = http_bind.parse().map_err(|_| "invalid --http-bind")?;

    if token.is_some() {
        log::info!("VPL bridge HTTP/WebSocket token authentication enabled");
    }
    let bridge = Arc::new(Bridge::new(
        Target::new(namespace.clone(), track.clone()),
        Target::new(namespace.clone(), event_track.clone()),
        token.clone(),
    ));
    let config = RelayConfig {
        relay,
        cert_der,
        auth_token,
        namespace,
        track,
        event_track,
    };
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
        assert_eq!(
            bridge.subscribe_to(&Target::new("demo", "chat")).await,
            Err("relay not connected".to_string())
        );
        assert_eq!(
            bridge.poll_from(&Target::new("demo", "chat")).await,
            Err("not subscribed".to_string())
        );
        assert_eq!(
            bridge.publish_event("event:button_a").await,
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

    #[test]
    fn validates_moqt_targets() {
        let default = Target::new("moqumoqu", "vpl");
        let value: serde_json::Value =
            serde_json::from_str(r#"{"namespace":"demo","track":"chat"}"#).unwrap();
        assert_eq!(
            target_from_json(&value, &default),
            Ok(Target::new("demo", "chat"))
        );
        let value: serde_json::Value = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(target_from_json(&value, &default), Ok(default.clone()));
        let value: serde_json::Value = serde_json::from_str(r#"{"track":""}"#).unwrap();
        assert!(target_from_json(&value, &default).is_err());
        let value: serde_json::Value = serde_json::from_str(r#"{"track":5}"#).unwrap();
        assert!(target_from_json(&value, &default).is_err());
    }

    #[tokio::test]
    async fn http_command_validates_and_reports_relay_state() {
        let bridge = Bridge::default();
        assert_eq!(
            handle_http_request("GET", "/health", "", None, b"", &bridge).await,
            (200, "text/plain; charset=utf-8", "ok\n".to_string())
        );
        let (status, _, body) = handle_http_request("GET", "/status", "", None, b"", &bridge).await;
        assert_eq!(status, 200);
        assert_eq!(body, "disconnected\n");
        let (status, _, _) =
            handle_http_request("POST", "/command", "text/plain", None, b"unknown", &bridge).await;
        assert_eq!(status, 400);
        let (status, _, _) = handle_http_request(
            "POST",
            "/command",
            "text/plain",
            None,
            b"text hello",
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
    }

    #[tokio::test]
    async fn http_event_broadcasts_to_websocket_clients() {
        let bridge = Bridge::default();
        let mut events = bridge.subscribe_events();
        let (status, content_type, body) = handle_http_request(
            "POST",
            "/event",
            "application/json",
            None,
            br#"{"name":"button_a"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
        assert_eq!(content_type, "application/json");
        assert!(body.contains("button_a"));
        assert!(body.contains("relay not connected"));
        assert_eq!(events.recv().await.unwrap(), "event:button_a");
        let (status, _, body) = handle_http_request(
            "POST",
            "/event",
            "application/json",
            None,
            br#"{"name":"button_a","value":"1"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
        assert!(body.contains("\"value\":\"1\""));
        assert_eq!(events.recv().await.unwrap(), "event:button_a=1");
        let (status, _, _) = handle_http_request(
            "POST",
            "/event",
            "application/json",
            None,
            br#"{"name":""}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 400);
        let (status, _, _) = handle_http_request(
            "POST",
            "/event",
            "application/json",
            None,
            br#"{"name":"button a"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 400);
        let (status, _, _) = handle_http_request(
            "POST",
            "/event",
            "application/json",
            None,
            br#"{"name":"button_a","value":"bad\u0001"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 400);
    }

    #[tokio::test]
    async fn token_auth_protects_http_and_websocket_query() {
        let bridge = Bridge::new(
            Target::new("moqumoqu", "vpl"),
            Target::new("moqumoqu", "vpl-events"),
            Some("bridge-token-1234".to_string()),
        );
        let (status, _, _) = handle_http_request("GET", "/health", "", None, b"", &bridge).await;
        assert_eq!(status, 401);
        let (status, _, _) = handle_http_request(
            "GET",
            "/health",
            "",
            Some("Bearer wrong-token-1234"),
            b"",
            &bridge,
        )
        .await;
        assert_eq!(status, 401);
        let (status, _, body) = handle_http_request(
            "GET",
            "/health",
            "",
            Some("Bearer bridge-token-1234"),
            b"",
            &bridge,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, "ok\n");
        assert!(bridge.token_matches(Some("bridge-token-1234")));
        assert!(!bridge.token_matches(None));
        assert_eq!(
            query_param(Some("token=bridge-token-1234&x=1"), "token"),
            Some("bridge-token-1234".to_string())
        );
        assert_eq!(
            query_param(Some("token=a%2Fb"), "token"),
            Some("a/b".to_string())
        );
    }

    #[tokio::test]
    async fn http_moqt_endpoints_validate_and_report_relay_state() {
        let bridge = Bridge::default();
        let (status, content_type, body) = handle_http_request(
            "POST",
            "/publish",
            "application/json",
            None,
            br#"{"namespace":"demo","track":"chat","text":"hello"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
        assert_eq!(content_type, "application/json");
        assert!(body.contains("relay not connected"));
        let (status, _, _) = handle_http_request(
            "POST",
            "/publish",
            "application/json",
            None,
            br#"{"text":5}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 400);
        let (status, _, _) = handle_http_request(
            "POST",
            "/subscribe",
            "application/json",
            None,
            br#"{"namespace":"demo","track":"chat"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
        let (status, _, _) = handle_http_request(
            "POST",
            "/poll",
            "application/json",
            None,
            br#"{"namespace":"demo","track":"chat"}"#,
            &bridge,
        )
        .await;
        assert_eq!(status, 503);
    }

    #[test]
    fn parses_websocket_json_commands() {
        let default = Target::new("moqumoqu", "vpl");
        let publish: serde_json::Value = serde_json::from_str(
            r#"{"type":"publish","namespace":"demo","track":"chat","text":"hello"}"#,
        )
        .unwrap();
        assert_eq!(
            parse_ws_json_command(&publish, &default),
            Ok(WsJsonCommand::Publish {
                target: Target::new("demo", "chat"),
                text: "hello".to_string(),
            })
        );
        let subscribe: serde_json::Value =
            serde_json::from_str(r#"{"type":"subscribe","track":"chat"}"#).unwrap();
        assert_eq!(
            parse_ws_json_command(&subscribe, &default),
            Ok(WsJsonCommand::Subscribe {
                target: Target::new("moqumoqu", "chat"),
            })
        );
        let unsubscribe: serde_json::Value =
            serde_json::from_str(r#"{"type":"unsubscribe"}"#).unwrap();
        assert_eq!(
            parse_ws_json_command(&unsubscribe, &default),
            Ok(WsJsonCommand::Unsubscribe {
                target: default.clone(),
            })
        );

        let missing_type: serde_json::Value = serde_json::from_str(r#"{"text":"hello"}"#).unwrap();
        assert!(parse_ws_json_command(&missing_type, &default).is_err());
        let unknown_type: serde_json::Value = serde_json::from_str(r#"{"type":"status"}"#).unwrap();
        assert!(parse_ws_json_command(&unknown_type, &default).is_err());
        let missing_text: serde_json::Value =
            serde_json::from_str(r#"{"type":"publish"}"#).unwrap();
        assert!(parse_ws_json_command(&missing_text, &default).is_err());
        let long_text = serde_json::json!({
            "type": "publish",
            "text": "x".repeat(MAX_PUBLISH_BYTES + 1),
        });
        assert!(parse_ws_json_command(&long_text, &default).is_err());
        let bad_track: serde_json::Value =
            serde_json::from_str(r#"{"type":"subscribe","track":""}"#).unwrap();
        assert!(parse_ws_json_command(&bad_track, &default).is_err());
    }
}
