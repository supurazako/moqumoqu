//! High-level MOQT client session API and SETUP helpers.
//!
//! [`exchange_setup`] opens the control stream and exchanges SETUP for callers
//! that need raw access. [`Session`] adds publishing, subscribing, request
//! routing, bounded object queues and QUIC keep-alive on top of the low-level
//! connection bootstrap.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use moqumoqu::{auth, control, data, params};

use crate::{
    connect::{connect, ConnectError, ConnectOptions},
    control::{read_message, read_message_wait, Message, ReadMessageError},
    stream::{StreamItem, read_stream_items},
};

pub use moqumoqu::control::LocationFilter;

pub const DEFAULT_MAX_OBJECT_BYTES: usize = 16 * 1024;
pub const DEFAULT_MAX_BUFFER_BYTES: usize = 32 * 1024;
pub const DEFAULT_SUBSCRIBE_QUEUE: usize = 16;
/// QUIC keep-alive interval for high-level sessions.
///
/// The QUIC default idle timeout is 30 seconds. A VPL bridge or device agent
/// can sit idle between commands, so the session sends keep-alive packets
/// well before that timeout. One side enabling keep-alive is sufficient.
pub const DEFAULT_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
const MAX_PENDING_ALIASES: usize = 64;
const MAX_PENDING_OBJECTS_PER_ALIAS: usize = 16;

#[derive(Debug)]
pub enum SetupError {
    Connection(noq::ConnectionError),
    Write(noq::WriteError),
    Read(ReadMessageError),
    UnexpectedMessage(u64),
}

impl fmt::Display for SetupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connection(error) => write!(formatter, "connection error: {error}"),
            Self::Write(error) => write!(formatter, "failed to send CLIENT_SETUP: {error}"),
            Self::Read(error) => write!(formatter, "failed to read SERVER_SETUP: {error}"),
            Self::UnexpectedMessage(kind) => {
                write!(formatter, "expected SETUP, got message {kind:#x}")
            }
        }
    }
}

impl std::error::Error for SetupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connection(error) => Some(error),
            Self::Write(error) => Some(error),
            Self::Read(error) => Some(error),
            Self::UnexpectedMessage(_) => None,
        }
    }
}

/// Client control stream and the server's SETUP message.
///
/// The caller must keep `send` alive for the lifetime of the session.
pub struct ClientControl {
    pub send: noq::SendStream,
    pub recv: noq::RecvStream,
    pub server_setup: Message,
}

/// Sends a CLIENT_SETUP message, accepts the server's control stream, and
/// validates that its first message is SETUP.
pub async fn exchange_setup(
    connection: &noq::Connection,
    client_setup_message: &[u8],
) -> Result<ClientControl, SetupError> {
    let mut send = connection
        .open_uni()
        .await
        .map_err(SetupError::Connection)?;
    send.write_all(client_setup_message)
        .await
        .map_err(SetupError::Write)?;
    let mut recv = connection
        .accept_uni()
        .await
        .map_err(SetupError::Connection)?;
    let server_setup = read_message(&mut recv).await.map_err(SetupError::Read)?;
    if server_setup.kind != control::SETUP {
        return Err(SetupError::UnexpectedMessage(server_setup.kind));
    }
    Ok(ClientControl {
        send,
        recv,
        server_setup,
    })
}

/// One object received on a subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedObject {
    pub track_alias: u64,
    pub group_id: u64,
    pub object_id: u64,
    pub payload: Vec<u8>,
}

/// One object returned by a FETCH request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedObject {
    pub group_id: u64,
    pub object_id: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscribeOptions {
    pub filter: LocationFilter,
    pub queue_capacity: usize,
}

impl Default for SubscribeOptions {
    fn default() -> Self {
        Self {
            filter: LocationFilter::NextObject,
            queue_capacity: DEFAULT_SUBSCRIBE_QUEUE,
        }
    }
}

/// Current connection state of a [`Session`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Connected,
    Disconnected,
}

#[derive(Debug)]
pub enum SessionError {
    Connect(ConnectError),
    Setup(SetupError),
    Connection(noq::ConnectionError),
    ClosedStream(noq::ClosedStream),
    Write(noq::WriteError),
    Finish(noq::ClosedStream),
    Read(ReadMessageError),
    Encode(moqumoqu::InvalidData),
    Decode(moqumoqu::DecodeError),
    Rejected { code: u64, reason: String },
    UnexpectedMessage(u64),
    ObjectTooLarge { len: usize, limit: usize },
    Stream(String),
    Closed,
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect(error) => write!(formatter, "connect failed: {error}"),
            Self::Setup(error) => write!(formatter, "SETUP failed: {error}"),
            Self::Connection(error) => write!(formatter, "connection failed: {error}"),
            Self::ClosedStream(error) => write!(formatter, "stream closed: {error}"),
            Self::Write(error) => write!(formatter, "write failed: {error}"),
            Self::Finish(error) => write!(formatter, "stream finish failed: {error}"),
            Self::Read(error) => write!(formatter, "read failed: {error}"),
            Self::Encode(error) => write!(formatter, "MOQT encode failed: {error}"),
            Self::Decode(error) => write!(formatter, "MOQT decode failed: {error}"),
            Self::Rejected { code, reason } => {
                write!(formatter, "request rejected ({code:#x}): {reason}")
            }
            Self::UnexpectedMessage(kind) => {
                write!(formatter, "unexpected control message {kind:#x}")
            }
            Self::ObjectTooLarge { len, limit } => {
                write!(
                    formatter,
                    "object of {len} bytes exceeds the {limit} byte limit"
                )
            }
            Self::Stream(message) => write!(formatter, "stream error: {message}"),
            Self::Closed => formatter.write_str("session or subscription is closed"),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connect(error) => Some(error),
            Self::Setup(error) => Some(error),
            Self::Connection(error) => Some(error),
            Self::ClosedStream(error) => Some(error),
            Self::Write(error) => Some(error),
            Self::Finish(error) => Some(error),
            Self::Read(error) => Some(error),
            Self::Encode(error) => Some(error),
            Self::Decode(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ConnectError> for SessionError {
    fn from(error: ConnectError) -> Self {
        Self::Connect(error)
    }
}

impl From<SetupError> for SessionError {
    fn from(error: SetupError) -> Self {
        Self::Setup(error)
    }
}

impl From<noq::ConnectionError> for SessionError {
    fn from(error: noq::ConnectionError) -> Self {
        Self::Connection(error)
    }
}

impl From<noq::ClosedStream> for SessionError {
    fn from(error: noq::ClosedStream) -> Self {
        Self::ClosedStream(error)
    }
}

impl From<noq::WriteError> for SessionError {
    fn from(error: noq::WriteError) -> Self {
        Self::Write(error)
    }
}

impl From<ReadMessageError> for SessionError {
    fn from(error: ReadMessageError) -> Self {
        Self::Read(error)
    }
}

impl From<moqumoqu::InvalidData> for SessionError {
    fn from(error: moqumoqu::InvalidData) -> Self {
        Self::Encode(error)
    }
}

impl From<moqumoqu::DecodeError> for SessionError {
    fn from(error: moqumoqu::DecodeError) -> Self {
        Self::Decode(error)
    }
}

struct RouterState {
    routes: HashMap<u64, tokio::sync::mpsc::Sender<Result<ReceivedObject, String>>>,
    pending: HashMap<u64, VecDeque<ReceivedObject>>,
    closed: bool,
}

struct Router {
    state: Mutex<RouterState>,
}

impl Router {
    fn new() -> Self {
        Self {
            state: Mutex::new(RouterState {
                routes: HashMap::new(),
                pending: HashMap::new(),
                closed: false,
            }),
        }
    }

    fn deliver(&self, object: ReceivedObject) {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return;
        }
        let alias = object.track_alias;
        if let Some(sender) = state.routes.get(&alias) {
            let _ = sender.try_send(Ok(object));
            return;
        }
        if state.pending.len() < MAX_PENDING_ALIASES || state.pending.contains_key(&alias) {
            let queue = state.pending.entry(alias).or_default();
            if queue.len() < MAX_PENDING_OBJECTS_PER_ALIAS {
                queue.push_back(object);
            }
        }
    }

    fn register(
        &self,
        alias: u64,
        sender: tokio::sync::mpsc::Sender<Result<ReceivedObject, String>>,
    ) {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return;
        }
        state.routes.insert(alias, sender.clone());
        if let Some(pending) = state.pending.remove(&alias) {
            for object in pending {
                let _ = sender.try_send(Ok(object));
            }
        }
    }

    fn remove(&self, alias: u64) {
        self.state.lock().unwrap().routes.remove(&alias);
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.routes.clear();
        state.pending.clear();
    }
}

struct FetchRouterState {
    routes: HashMap<u64, tokio::sync::mpsc::UnboundedSender<Result<Option<FetchedObject>, String>>>,
}

struct FetchRouter {
    state: Mutex<FetchRouterState>,
}

impl FetchRouter {
    fn new() -> Self {
        Self {
            state: Mutex::new(FetchRouterState {
                routes: HashMap::new(),
            }),
        }
    }

    fn register(
        &self,
        request_id: u64,
        sender: tokio::sync::mpsc::UnboundedSender<Result<Option<FetchedObject>, String>>,
    ) {
        self.state.lock().unwrap().routes.insert(request_id, sender);
    }

    fn deliver(&self, request_id: u64, object: FetchedObject) {
        if let Some(sender) = self.state.lock().unwrap().routes.get(&request_id) {
            let _ = sender.send(Ok(Some(object)));
        }
    }

    fn finish(&self, request_id: u64, error: Option<String>) {
        if let Some(sender) = self
            .state
            .lock()
            .unwrap()
            .routes
            .remove(&request_id)
        {
            let _ = sender.send(error.map_or(Ok(None), Err));
        }
    }

    fn remove(&self, request_id: u64) {
        self.state.lock().unwrap().routes.remove(&request_id);
    }
}

struct SessionShared {
    _endpoint: noq::Endpoint,
    connection: noq::Connection,
    _control_send: noq::SendStream,
    _control_recv: noq::RecvStream,
    router: Arc<Router>,
    fetch_router: Arc<FetchRouter>,
    publishers: Mutex<HashMap<(Vec<Vec<u8>>, Vec<u8>), Arc<PublisherState>>>,
    auth_token: Option<Vec<u8>>,
    max_object_bytes: usize,
    next_request: Mutex<u64>,
    next_track_alias: Mutex<u64>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl SessionShared {
    fn next_request_id(&self) -> u64 {
        let mut next = self.next_request.lock().unwrap();
        let id = *next;
        *next += 2;
        id
    }

    fn next_track_alias(&self) -> u64 {
        let mut next = self.next_track_alias.lock().unwrap();
        let alias = *next;
        *next += 1;
        alias
    }

    fn find_publisher(&self, namespace: &[Vec<u8>], track: &[u8]) -> Option<Arc<PublisherState>> {
        self.publishers
            .lock()
            .unwrap()
            .get(&(namespace.to_vec(), track.to_vec()))
            .cloned()
    }

    fn add_auth_token(&self, parameters: &mut Vec<params::Entry>) -> Result<(), SessionError> {
        if let Some(token) = &self.auth_token {
            auth::add_bearer_parameter(parameters, token)?;
        }
        Ok(())
    }
}

impl Drop for SessionShared {
    fn drop(&mut self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        self.connection.close(0u32.into(), b"session dropped");
    }
}

/// High-level MOQT session on top of the low-level `connect`/`exchange_setup`.
///
/// It owns the QUIC endpoint, routes incoming subgroup streams by Track Alias
/// to subscriptions, and fans published objects out to relay-created
/// subscriber aliases (or the PUBLISH alias for relay caching).
///
/// Sessions enable QUIC keep-alive at [`DEFAULT_KEEP_ALIVE_INTERVAL`] so idle
/// publishers and subscribers survive the default 30-second QUIC idle timeout.
/// Keep the `Session` (or a publisher/subscription created from it) alive for
/// as long as the session is needed.
pub struct Session {
    shared: Arc<SessionShared>,
}

impl Session {
    /// Connects using the default object-size and receive-buffer limits.
    pub async fn connect(options: ConnectOptions<'_>) -> Result<Self, SessionError> {
        Self::connect_with_limits(options, DEFAULT_MAX_OBJECT_BYTES, DEFAULT_MAX_BUFFER_BYTES).await
    }

    /// Connects with explicit object-size and receive-buffer limits.
    /// Received and published objects larger than `max_object_bytes` are
    /// rejected.
    pub async fn connect_with_limits(
        mut options: ConnectOptions<'_>,
        max_object_bytes: usize,
        max_buffer_bytes: usize,
    ) -> Result<Self, SessionError> {
        // High-level sessions are expected to stay open while idle (for
        // example, a publisher waiting for the first Blockly command).
        options
            .transport
            .keep_alive_interval(Some(DEFAULT_KEEP_ALIVE_INTERVAL));
        let auth_token = options
            .profile
            .auth_token()
            .filter(|token| !token.is_empty())
            .map(|token| token.to_vec());
        let authority = options.server_addr.to_string();
        let (endpoint, connection) = connect(options).await?;
        let setup = control::encode_setup_with_options(b"/", authority.as_bytes(), 32, 4);
        let control = exchange_setup(&connection, &setup).await?;

        let router = Arc::new(Router::new());
        let fetch_router = Arc::new(FetchRouter::new());
        let incoming_task = spawn_incoming_objects(
            connection.clone(),
            router.clone(),
            fetch_router.clone(),
            max_object_bytes,
            max_buffer_bytes,
        );

        let shared = Arc::new(SessionShared {
            _endpoint: endpoint,
            connection,
            _control_send: control.send,
            _control_recv: control.recv,
            router,
            fetch_router,
            publishers: Mutex::new(HashMap::new()),
            auth_token,
            max_object_bytes,
            next_request: Mutex::new(0),
            next_track_alias: Mutex::new(1),
            tasks: Mutex::new(Vec::new()),
        });
        let request_task = spawn_request_router(shared.clone());
        shared
            .tasks
            .lock()
            .unwrap()
            .extend([incoming_task, request_task]);
        Ok(Self { shared })
    }

    pub fn connection(&self) -> &noq::Connection {
        &self.shared.connection
    }

    pub fn close(&self, code: u32, reason: &[u8]) {
        self.shared.connection.close(code.into(), reason);
    }

    /// Returns whether the session's QUIC connection is still open.
    pub fn state(&self) -> SessionState {
        if self.shared.connection.close_reason().is_some() {
            SessionState::Disconnected
        } else {
            SessionState::Connected
        }
    }

    /// Waits until the session's QUIC connection closes and returns the reason.
    pub async fn wait_disconnected(&self) -> noq::ConnectionError {
        self.shared.connection.closed().await
    }

    pub async fn publish_track(
        &self,
        namespace: &[&[u8]],
        track: &[u8],
    ) -> Result<TrackPublisher, SessionError> {
        let key = (
            namespace.iter().map(|field| field.to_vec()).collect(),
            track.to_vec(),
        );
        if self.shared.publishers.lock().unwrap().contains_key(&key) {
            return Err(SessionError::Stream(
                "track is already published on this session".into(),
            ));
        }
        let request_id = self.shared.next_request_id();
        let track_alias = self.shared.next_track_alias();
        let mut parameters = vec![params::Entry {
            kind: params::FORWARD,
            value: params::Value::Uint8(1),
        }];
        self.shared.add_auth_token(&mut parameters)?;
        let message = control::encode_publish_with_parameters(
            request_id,
            namespace,
            track,
            track_alias,
            &parameters,
            &[],
        )?;
        let (mut send, mut recv) = self.shared.connection.open_bi().await?;
        send.write_all(&message).await?;
        let response = read_message(&mut recv).await?;
        match response.kind {
            control::REQUEST_OK => {}
            control::REQUEST_ERROR => return Err(request_error(&response.payload)),
            kind => return Err(SessionError::UnexpectedMessage(kind)),
        }
        let state = Arc::new(PublisherState {
            namespace: key.0.clone(),
            track: key.1.clone(),
            track_alias,
            aliases: Mutex::new(PublisherAliases {
                active: HashSet::new(),
                largest: None,
            }),
        });
        self.shared
            .publishers
            .lock()
            .unwrap()
            .insert(key, state.clone());
        Ok(TrackPublisher {
            shared: self.shared.clone(),
            state,
            next_group: Mutex::new(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_secs())
                    .unwrap_or(1),
            ),
            _publish_streams: (send, recv),
        })
    }

    pub async fn subscribe(
        &self,
        namespace: &[&[u8]],
        track: &[u8],
    ) -> Result<Subscription, SessionError> {
        self.subscribe_with_options(namespace, track, SubscribeOptions::default())
            .await
    }

    pub async fn subscribe_with_options(
        &self,
        namespace: &[&[u8]],
        track: &[u8],
        options: SubscribeOptions,
    ) -> Result<Subscription, SessionError> {
        let request_id = self.shared.next_request_id();
        let mut parameters = control::subscribe_parameters(options.filter, &[], 0, 0, None)?;
        self.shared.add_auth_token(&mut parameters)?;
        let message =
            control::encode_subscribe_with_parameters(request_id, namespace, track, &parameters)?;
        let (mut send, mut recv) = self.shared.connection.open_bi().await?;
        send.write_all(&message).await?;
        let response = read_message(&mut recv).await?;
        let track_alias = match response.kind {
            control::SUBSCRIBE_OK => {
                control::parse_subscribe_ok_full(&response.payload)?.track_alias
            }
            control::REQUEST_ERROR => return Err(request_error(&response.payload)),
            kind => return Err(SessionError::UnexpectedMessage(kind)),
        };
        let (sender, receiver) = tokio::sync::mpsc::channel(options.queue_capacity.max(1));
        self.shared.router.register(track_alias, sender);
        Ok(Subscription {
            receiver,
            track_alias,
            request_id,
            router: self.shared.router.clone(),
            request_streams: (send, recv),
        })
    }

    /// Fetches the cached objects of `group_id` on a track from the relay.
    pub async fn fetch_group(
        &self,
        namespace: &[&[u8]],
        track: &[u8],
        group_id: u64,
    ) -> Result<Vec<FetchedObject>, SessionError> {
        let request_id = self.shared.next_request_id();
        let mut parameters = vec![control::location_filter_entry(
            LocationFilter::AbsoluteStartGroupEnd {
                start_group: group_id,
                start_object: 0,
                end_group: group_id,
            },
        )?];
        self.shared.add_auth_token(&mut parameters)?;
        let message =
            control::encode_fetch_with_parameters(request_id, namespace, track, &parameters)?;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        self.shared.fetch_router.register(request_id, sender);
        let result = async {
            let (mut send, mut recv) = self.shared.connection.open_bi().await?;
            send.write_all(&message).await?;
            let response = read_message(&mut recv).await?;
            match response.kind {
                control::FETCH_OK => {
                    control::parse_fetch_ok(&response.payload)?;
                }
                control::REQUEST_ERROR => return Err(request_error(&response.payload)),
                kind => return Err(SessionError::UnexpectedMessage(kind)),
            }
            let collect = async {
                let mut objects = Vec::new();
                loop {
                    match receiver.recv().await {
                        Some(Ok(Some(object))) => objects.push(object),
                        Some(Ok(None)) => break Ok(objects),
                        Some(Err(message)) => break Err(SessionError::Stream(message)),
                        None => break Err(SessionError::Closed),
                    }
                }
            };
            let fetched = match tokio::time::timeout(Duration::from_secs(10), collect).await {
                Ok(result) => result?,
                Err(_) => return Err(SessionError::Stream("fetch timed out".into())),
            };
            let _ = send.finish();
            Ok(fetched)
        }
        .await;
        self.shared.fetch_router.remove(request_id);
        result
    }
}

fn request_error(payload: &[u8]) -> SessionError {
    match control::parse_request_error(payload) {
        Ok(error) => SessionError::Rejected {
            code: error.code,
            reason: error.reason,
        },
        Err(error) => SessionError::Decode(error),
    }
}

pub struct TrackPublisher {
    shared: Arc<SessionShared>,
    state: Arc<PublisherState>,
    next_group: Mutex<u64>,
    _publish_streams: (noq::SendStream, noq::RecvStream),
}

impl TrackPublisher {
    pub fn track_alias(&self) -> u64 {
        self.state.track_alias
    }

    /// Publishes `payload` as object 0 of a fresh group. Returns the group ID.
    /// Objects larger than the session's object-size limit are rejected.
    pub async fn publish_object(&self, payload: &[u8]) -> Result<u64, SessionError> {
        self.publish_group(&[payload]).await
    }

    /// Publishes all payloads as Objects in one fresh Group, in order.
    /// Returns the group ID. Objects larger than the session's object-size
    /// limit are rejected before any stream is opened.
    pub async fn publish_group(&self, payloads: &[&[u8]]) -> Result<u64, SessionError> {
        if payloads.is_empty() {
            return Err(SessionError::Stream(
                "publish_group requires at least one object".into(),
            ));
        }
        for payload in payloads {
            if payload.len() > self.shared.max_object_bytes {
                return Err(SessionError::ObjectTooLarge {
                    len: payload.len(),
                    limit: self.shared.max_object_bytes,
                });
            }
        }
        let group_id = {
            let mut next = self.next_group.lock().unwrap();
            let group = *next;
            *next += 1;
            group
        };
        let last_object_id = (payloads.len() - 1) as u64;
        let targets = {
            let mut aliases = self.state.aliases.lock().unwrap();
            aliases.largest = Some((group_id, last_object_id));
            let mut targets: Vec<u64> = aliases.active.iter().copied().collect();
            targets.sort_unstable();
            if targets.is_empty() {
                // With no relay subscriber yet, use the PUBLISH alias to fill
                // the relay cache.
                targets.push(self.state.track_alias);
            }
            targets
        };
        for alias in targets {
            let mut stream = self.shared.connection.open_uni().await?;
            let mut bytes = data::encode_subgroup_header(alias, group_id, 128, true);
            for payload in payloads {
                // Objects in a group are sequential, so the ID delta is 0.
                bytes.extend_from_slice(&data::encode_object(0, payload));
            }
            stream.write_all(&bytes).await?;
            stream.finish().map_err(SessionError::Finish)?;
        }
        Ok(group_id)
    }
}

impl Drop for TrackPublisher {
    fn drop(&mut self) {
        let mut publishers = self.shared.publishers.lock().unwrap();
        let key = (self.state.namespace.clone(), self.state.track.clone());
        if publishers
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.state))
        {
            publishers.remove(&key);
        }
    }
}

struct PublisherState {
    namespace: Vec<Vec<u8>>,
    track: Vec<u8>,
    track_alias: u64,
    aliases: Mutex<PublisherAliases>,
}

struct PublisherAliases {
    active: HashSet<u64>,
    largest: Option<(u64, u64)>,
}

impl PublisherState {
    fn largest(&self) -> Option<(u64, u64)> {
        self.aliases.lock().unwrap().largest
    }

    fn remove_alias(&self, alias: u64) {
        self.aliases.lock().unwrap().active.remove(&alias);
    }
}

fn spawn_incoming_objects(
    connection: noq::Connection,
    router: Arc<Router>,
    fetch_router: Arc<FetchRouter>,
    max_object_bytes: usize,
    max_buffer_bytes: usize,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let stream = match connection.accept_uni().await {
                Ok(stream) => stream,
                Err(_) => break,
            };
            let router = router.clone();
            let fetch_router = fetch_router.clone();
            tokio::spawn(async move {
                let mut stream = stream;
                let mut fetch_request_id = None;
                let result =
                    read_stream_items(&mut stream, max_object_bytes, max_buffer_bytes, |item| {
                        match item {
                            StreamItem::Subgroup(item) => {
                                if let Some(payload) = item.object.payload {
                                    router.deliver(ReceivedObject {
                                        track_alias: item.track_alias,
                                        group_id: item.group_id,
                                        object_id: item.object.object_id,
                                        payload: payload.to_vec(),
                                    });
                                }
                            }
                            StreamItem::FetchStart { request_id } => {
                                fetch_request_id = Some(request_id);
                            }
                            StreamItem::FetchObject(item) => {
                                fetch_router.deliver(
                                    item.request_id,
                                    FetchedObject {
                                        group_id: item.group_id,
                                        object_id: item.object_id,
                                        payload: item.payload.to_vec(),
                                    },
                                );
                            }
                        }
                    })
                    .await;
                if let Some(request_id) = fetch_request_id {
                    fetch_router.finish(request_id, result.err().map(|error| error.to_string()));
                }
            });
        }
        router.close();
    })
}

fn spawn_request_router(shared: Arc<SessionShared>) -> tokio::task::JoinHandle<()> {
    let weak = Arc::downgrade(&shared);
    let connection = shared.connection.clone();
    tokio::spawn(async move {
        loop {
            let (send, recv) = match connection.accept_bi().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let weak = weak.clone();
            tokio::spawn(async move {
                handle_incoming_request(weak, send, recv).await;
            });
        }
    })
}

async fn handle_incoming_request(
    shared: std::sync::Weak<SessionShared>,
    mut send: noq::SendStream,
    mut recv: noq::RecvStream,
) {
    let Ok(message) = read_message(&mut recv).await else {
        return;
    };
    let Some(shared) = shared.upgrade() else {
        return;
    };
    match message.kind {
        control::SUBSCRIBE => {
            let Ok(request) = control::parse_track_status(&message.payload) else {
                let _ = send
                    .write_all(&control::encode_request_error(
                        control::request_error_code::MALFORMED_TRACK,
                        0,
                        b"malformed SUBSCRIBE",
                    ))
                    .await;
                return;
            };
            let Some(state) = shared.find_publisher(&request.namespace, &request.track) else {
                let _ = send
                    .write_all(&control::encode_request_error(
                        control::request_error_code::DOES_NOT_EXIST,
                        0,
                        b"track not found",
                    ))
                    .await;
                return;
            };
            let alias = shared.next_track_alias();
            drop(shared);
            serve_publisher_subscription(state, alias, send, recv).await;
        }
        control::TRACK_STATUS => {
            let response = match control::parse_track_status(&message.payload) {
                Ok(request) => match shared.find_publisher(&request.namespace, &request.track) {
                    Some(state) => control::encode_request_ok_largest(state.largest()),
                    None => control::encode_request_error(
                        control::request_error_code::DOES_NOT_EXIST,
                        0,
                        b"track not found",
                    ),
                },
                Err(_) => control::encode_request_error(
                    control::request_error_code::MALFORMED_TRACK,
                    0,
                    b"malformed TRACK_STATUS",
                ),
            };
            let _ = send.write_all(&response).await;
        }
        control::FETCH => {
            let _ = send
                .write_all(&control::encode_request_error(
                    control::request_error_code::NOT_SUPPORTED,
                    0,
                    b"FETCH is not supported by this publisher",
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
}

async fn serve_publisher_subscription(
    state: Arc<PublisherState>,
    alias: u64,
    mut send: noq::SendStream,
    mut recv: noq::RecvStream,
) {
    let largest = {
        let mut aliases = state.aliases.lock().unwrap();
        aliases.active.insert(alias);
        aliases.largest
    };
    if send
        .write_all(&control::encode_subscribe_ok_with_largest(alias, largest))
        .await
        .is_err()
    {
        state.remove_alias(alias);
        return;
    }
    loop {
        match read_message_wait(&mut recv).await {
            Ok(update) if update.kind == control::REQUEST_UPDATE => {
                let largest = state.largest();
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
    state.remove_alias(alias);
}

pub struct Subscription {
    receiver: tokio::sync::mpsc::Receiver<Result<ReceivedObject, String>>,
    track_alias: u64,
    request_id: u64,
    router: Arc<Router>,
    request_streams: (noq::SendStream, noq::RecvStream),
}

impl Subscription {
    pub fn track_alias(&self) -> u64 {
        self.track_alias
    }

    /// Waits for the next object routed to this subscription.
    pub async fn next_object(&mut self) -> Result<ReceivedObject, SessionError> {
        match self.receiver.recv().await {
            Some(Ok(object)) => Ok(object),
            Some(Err(message)) => Err(SessionError::Stream(message)),
            None => Err(SessionError::Closed),
        }
    }

    /// Sends REQUEST_UPDATE FORWARD=0/1 for this subscription and waits for
    /// the relay's response.
    pub async fn set_forward(&mut self, forward: bool) -> Result<(), SessionError> {
        let message = control::encode_request_update_forward(self.request_id, forward);
        let (send, recv) = &mut self.request_streams;
        send.write_all(&message).await?;
        let response = read_message(recv).await?;
        match response.kind {
            control::REQUEST_OK => Ok(()),
            control::REQUEST_ERROR => Err(request_error(&response.payload)),
            kind => Err(SessionError::UnexpectedMessage(kind)),
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.router.remove(self.track_alias);
    }
}
