//! Per-connection MOQT session handling and object forwarding.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use moqumoqu::{control, data, datagram, fetch, params, varint};
use noq::{Connection, RecvStream, SendStream};
use tokio::sync::Mutex;

use crate::cache::CachedObject;
use crate::filters::FilterSet;
use crate::policy::{AuthPolicy, Operation};
use crate::state::{
    NamespaceSubscription, Publisher, SessionHandle, SessionId, Shared, Subscription, TrackName,
    TrackSubscription,
};
use crate::upstream;

/// Reads complete control messages while preserving any bytes that belong to
/// the next message.
const MAX_FILTER_RANGES: u64 = 32;

pub(crate) struct MessageReader {
    recv: RecvStream,
    buffer: Vec<u8>,
}

impl MessageReader {
    pub(crate) fn new(recv: RecvStream) -> Self {
        Self {
            recv,
            buffer: Vec::new(),
        }
    }

    pub(crate) async fn next(&mut self) -> Result<(u64, Vec<u8>), Box<dyn Error + Send + Sync>> {
        loop {
            if let Ok(message) = control::parse_message(&self.buffer) {
                let kind = message.kind;
                let payload = message.payload.to_vec();
                let consumed = message.consumed;
                self.buffer.drain(..consumed);
                return Ok((kind, payload));
            }
            if self.buffer.len() > 1_048_576 {
                return Err("control message exceeds 1 MiB".into());
            }
            let mut chunk = [0u8; 4096];
            match self.recv.read(&mut chunk).await? {
                Some(n) if n > 0 => self.buffer.extend_from_slice(&chunk[..n]),
                _ => return Err("stream closed".into()),
            }
        }
    }
}

pub async fn handle_connection(
    connection: Connection,
    state: Shared,
    zero_rtt: bool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    {
        let state = state.read().await;
        if !state.has_session_capacity() {
            log::warn!("rejecting connection: session limit reached");
            connection.close(0u32.into(), b"TOO_MANY_SESSIONS");
            return Ok(());
        }
    }
    let session_id = state.read().await.next_session();
    log::info!("session {session_id}: connected");

    // The client opens a unidirectional control stream and sends SETUP first.
    let client_control = connection.accept_uni().await?;
    let mut control_reader = MessageReader::new(client_control);
    let (kind, setup_payload) = match control_reader.next().await {
        Ok(message) => message,
        Err(error) => {
            log::warn!("session {session_id}: malformed or incomplete SETUP: {error}");
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            return Err(error);
        }
    };
    if kind != control::SETUP {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("expected SETUP, got {kind:#x}").into());
    }
    let client_setup = match control::parse_setup_options(&setup_payload) {
        Ok(setup) => setup,
        Err(error) => {
            log::warn!("session {session_id}: malformed SETUP options: {error}");
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            return Err(format!("malformed SETUP: {error}").into());
        }
    };
    log::info!(
        "session {session_id}: client limits filter_ranges={} request_updates={} auth_cache={}",
        client_setup.max_filter_ranges,
        client_setup.max_request_updates,
        client_setup.max_auth_token_cache_size
    );

    // The server replies with SETUP on its own control stream.
    let mut server_control = connection.open_uni().await?;
    server_control
        .write_all(&control::encode_server_setup_with_limits(4096, 32, 0))
        .await?;
    let control_send = Arc::new(Mutex::new(server_control));
    // Publisher aliases are per session, so data streams and datagrams can be
    // mapped back to their full track name. The same map is shared with the
    // state so a relay-initiated SUBSCRIBE can register its alias.
    let aliases: Arc<Mutex<HashMap<u64, TrackName>>> = Arc::new(Mutex::new(HashMap::new()));
    let session_handle = SessionHandle {
        connection: connection.clone(),
        aliases: aliases.clone(),
        control_send: control_send.clone(),
        next_request: Arc::new(std::sync::atomic::AtomicU64::new(1)),
        token_cache: Arc::new(Mutex::new(moqumoqu::auth::TokenCache::new(4096))),
        seen_requests: Arc::new(Mutex::new(std::collections::HashSet::new())),
        authorized_tokens: Arc::new(Mutex::new(HashSet::new())),
        auth_failures: Arc::new(Mutex::new(crate::policy::AuthFailureWindow::default())),
    };
    {
        let mut state = state.write().await;
        if !state.has_session_capacity() {
            drop(state);
            log::warn!("session {session_id}: rejected: session limit reached");
            connection.close(0u32.into(), b"TOO_MANY_SESSIONS");
            return Ok(());
        }
        state.add_session(session_id, session_handle);
    }

    // Only GOAWAY is valid on the control stream after SETUP.
    let control_connection = connection.clone();
    tokio::spawn(async move {
        match control_reader.next().await {
            Ok((control::GOAWAY, _)) => {
                log::info!("session {session_id}: GOAWAY");
                control_connection.close(0u32.into(), b"GOAWAY");
            }
            Ok((kind, _)) => {
                log::error!("session {session_id}: unexpected control message {kind:#x}");
                control_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            }
            Err(_) => {}
        }
    });

    // Incoming unidirectional data streams.
    let uni_connection = connection.clone();
    let uni_aliases = aliases.clone();
    let uni_state = state.clone();
    tokio::spawn(async move {
        loop {
            let stream = match uni_connection.accept_uni().await {
                Ok(stream) => stream,
                Err(_) => break,
            };
            let aliases = uni_aliases.clone();
            let state = uni_state.clone();
            let connection = uni_connection.clone();
            tokio::spawn(async move {
                if let Err(error) = forward_data_stream(stream, aliases, state, connection).await {
                    log::warn!("data stream ended: {error}");
                }
            });
        }
    });

    // Incoming object datagrams.
    let datagram_connection = connection.clone();
    let datagram_aliases = aliases.clone();
    let datagram_state = state.clone();
    tokio::spawn(async move {
        if zero_rtt {
            log::info!("session {session_id}: waiting for 0-RTT authentication before datagrams");
            if let Err(error) = datagram_connection.authenticated().await {
                log::warn!("session {session_id}: 0-RTT datagrams discarded: {error}");
                return;
            }
        }
        loop {
            let data = match datagram_connection.read_datagram().await {
                Ok(data) => data,
                Err(_) => break,
            };
            if let Err(error) = forward_datagram(
                &data,
                &datagram_aliases,
                &datagram_state,
                &datagram_connection,
            )
            .await
            {
                log::warn!("datagram forwarding failed: {error}");
            }
        }
    });

    // Bidirectional request streams.
    loop {
        match connection.accept_bi().await {
            Ok((send, recv)) => {
                let state = state.clone();
                let aliases = aliases.clone();
                let connection = connection.clone();
                tokio::spawn(async move {
                    if let Err(error) =
                        handle_request(send, recv, session_id, connection.clone(), state, aliases)
                            .await
                    {
                        // A malformed request frame or payload is a protocol
                        // violation; do not leave the session silently alive.
                        log::warn!("session {session_id}: request failed: {error}");
                        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                    }
                });
            }
            Err(error) => {
                log::info!("session {session_id}: closed: {error}");
                break;
            }
        }
    }

    let removed = state.write().await.remove_session(session_id);
    for namespace in removed.namespaces {
        notify_namespaces(&state, &namespace, true).await;
    }
    for (_track, subscriptions) in removed.tracks {
        send_publish_done_to(
            subscriptions,
            control::publish_done_status::TRACK_ENDED,
            b"publisher disconnected",
        )
        .await;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestAction {
    PublishNamespace,
    Publish,
    Subscribe,
    SubscribeNamespace,
    SubscribeTracks,
    TrackStatus,
    Fetch,
    RejectNotSupported,
    CloseSession,
}

fn classify_request(kind: u64) -> RequestAction {
    match kind {
        control::PUBLISH_NAMESPACE => RequestAction::PublishNamespace,
        control::PUBLISH => RequestAction::Publish,
        control::SUBSCRIBE => RequestAction::Subscribe,
        control::SUBSCRIBE_NAMESPACE => RequestAction::SubscribeNamespace,
        control::SUBSCRIBE_TRACKS => RequestAction::SubscribeTracks,
        control::TRACK_STATUS => RequestAction::TrackStatus,
        control::FETCH => RequestAction::Fetch,
        kind if control::is_request_first(kind) => RequestAction::RejectNotSupported,
        _ => RequestAction::CloseSession,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestAuthError {
    MalformedToken,
    Unauthorized,
}

impl RequestAuthError {
    fn code(self) -> u64 {
        match self {
            Self::MalformedToken => control::request_error_code::MALFORMED_AUTH_TOKEN,
            Self::Unauthorized => control::request_error_code::UNAUTHORIZED,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::MalformedToken => "malformed authorization token",
            Self::Unauthorized => "missing, unknown or out-of-scope token",
        }
    }
}

/// Resolves any AUTHORIZATION_TOKEN parameter through the session's alias
/// cache and returns the request's token value together with the relay policy.
async fn resolve_authorization_token(
    state: &Shared,
    session_id: SessionId,
    parameters: &[params::Entry],
) -> Result<
    (
        Option<(u64, Vec<u8>)>,
        Option<Arc<AuthPolicy>>,
        Arc<Mutex<HashSet<Vec<u8>>>>,
    ),
    RequestAuthError,
> {
    let (cache, policy, authorized_tokens) = {
        let state = state.read().await;
        let Some(handle) = state.sessions.get(&session_id) else {
            return Err(RequestAuthError::Unauthorized);
        };
        (
            handle.token_cache.clone(),
            state.auth_policy(),
            handle.authorized_tokens.clone(),
        )
    };
    let mut cache = cache.lock().await;
    let mut resolved = None;
    let mut seen = false;
    for entry in parameters {
        if entry.kind != params::AUTHORIZATION_TOKEN {
            continue;
        }
        if seen {
            return Err(RequestAuthError::MalformedToken);
        }
        seen = true;
        let params::Value::Bytes(body) = &entry.value else {
            return Err(RequestAuthError::MalformedToken);
        };
        let (token, _) =
            moqumoqu::auth::Token::parse(body).map_err(|_| RequestAuthError::MalformedToken)?;
        match cache.resolve(&token) {
            Ok(Some(value)) => resolved = Some(value),
            Ok(None) => {}
            Err(moqumoqu::auth::AuthError::InvalidToken) => {
                return Err(RequestAuthError::MalformedToken);
            }
            Err(_) => return Err(RequestAuthError::Unauthorized),
        }
    }
    Ok((resolved, policy, authorized_tokens))
}

async fn authorize_request(
    state: &Shared,
    session_id: SessionId,
    parameters: &[params::Entry],
    operation: Operation,
    namespace: &[Vec<u8>],
    track: Option<&[u8]>,
) -> Result<Option<String>, RequestAuthError> {
    let public_view = state.read().await.public_view();
    let (resolved, policy, authorized_tokens) =
        resolve_authorization_token(state, session_id, parameters).await?;
    let Some(policy) = policy else {
        return Ok(None);
    };
    let token_value = match resolved {
        Some((_token_type, token_value)) => token_value,
        None => {
            if operation == Operation::Subscribe
                && track.is_some()
                && public_view
                    .as_ref()
                    .is_some_and(|prefix| namespace_matches_prefix(namespace, prefix))
            {
                return Ok(Some("public-view".to_owned()));
            }
            return Err(RequestAuthError::Unauthorized);
        }
    };
    let Some(label) = policy.authorize(&token_value, operation, namespace, track) else {
        return Err(RequestAuthError::Unauthorized);
    };
    authorized_tokens.lock().await.insert(token_value);
    Ok(Some(label.to_owned()))
}

fn uint8_parameter(parameters: &[params::Entry], kind: u64) -> Option<u8> {
    parameters.iter().find_map(|entry| {
        if entry.kind == kind
            && let params::Value::Uint8(value) = entry.value
        {
            Some(value)
        } else {
            None
        }
    })
}

pub(crate) fn timeout_parameter(parameters: &[params::Entry], kind: u64) -> Option<Duration> {
    parameters.iter().find_map(|entry| {
        if entry.kind == kind
            && let params::Value::VarInt(value) = entry.value
            && value > 0
        {
            Some(Duration::from_millis(value))
        } else {
            None
        }
    })
}

fn min_timeout(first: Option<Duration>, second: Option<Duration>) -> Option<Duration> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.min(second)),
        (Some(timeout), None) | (None, Some(timeout)) => Some(timeout),
        (None, None) => None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn reject_unauthorized(
    send: &mut SendStream,
    state: &Shared,
    session_id: SessionId,
    parameters: &[params::Entry],
    operation: Operation,
    namespace: &[Vec<u8>],
    track: Option<&[u8]>,
) -> Result<bool, Box<dyn Error + Send + Sync>> {
    match authorize_request(
        state, session_id, parameters, operation, namespace, track,
    )
    .await
    {
        Ok(label) => {
            if let Some(label) = label {
                log::debug!("session {session_id}: authorized as {label}");
            }
            Ok(false)
        }
        Err(error) => {
            let (failure_log, session) = {
                let state = state.read().await;
                (
                    state.auth_failure_log(),
                    state.sessions.get(&session_id).map(|handle| {
                        (handle.connection.clone(), handle.auth_failures.clone())
                    }),
                )
            };
            let exceeded = match &session {
                Some((_, window)) => window.lock().await.record(),
                None => false,
            };
            let suppressed = failure_log.lock().await.record();
            if let Some(suppressed) = suppressed {
                if suppressed == 0 {
                    log::warn!("session {session_id}: authorization failed: {}", error.label());
                } else {
                    log::warn!(
                        "session {session_id}: authorization failed: {} ({suppressed} similar failures suppressed)",
                        error.label()
                    );
                }
            }
            send.write_all(&control::encode_request_error(
                error.code(),
                0,
                b"authorization failed",
            ))
            .await?;
            if exceeded {
                if let Some((connection, _)) = session {
                    log::warn!(
                        "session {session_id}: closing after repeated authorization failures"
                    );
                    connection.close(0u32.into(), b"TOO_MANY_AUTH_FAILURES");
                }
            }
            Ok(true)
        }
    }
}

async fn handle_request(
    mut send: SendStream,
    recv: RecvStream,
    session_id: SessionId,
    connection: Connection,
    state: Shared,
    aliases: Arc<Mutex<HashMap<u64, TrackName>>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if recv.is_0rtt() {
        // 0-RTT request bytes may be a replay. Wait until QUIC has proven the
        // handshake is fresh before reading them; rejected early data is
        // closed by QUIC and never reaches relay state.
        log::info!("session {session_id}: waiting for 0-RTT authentication before request");
        if let Err(error) = connection.authenticated().await {
            log::warn!("session {session_id}: 0-RTT request discarded: {error}");
            return Ok(());
        }
    }
    let mut reader = MessageReader::new(recv);
    let (kind, payload) = reader.next().await?;

    if control::is_request_first(kind) {
        let (request_id, _) = varint::get(&payload)?;
        if request_id % 2 != 0 || !record_request(&state, session_id, request_id).await {
            log::error!("session {session_id}: invalid or duplicate request id {request_id}");
            connection.close(4u32.into(), b"INVALID_REQUEST_ID");
            return Ok(());
        }
    }

    match classify_request(kind) {
        RequestAction::PublishNamespace => {
            let request = control::parse_publish_namespace(&payload)?;
            if reject_unauthorized(
                &mut send,
                &state,
                session_id,
                &request.parameters,
                Operation::Publish,
                &request.namespace,
                None,
            )
            .await?
            {
                return Ok(());
            }
            let namespace = request.namespace.clone();
            log::info!(
                "session {session_id}: PUBLISH_NAMESPACE {} (request {})",
                TrackName::new(namespace.clone(), b"*".to_vec()).label(),
                request.request_id
            );
            state
                .write()
                .await
                .add_namespace(namespace.clone(), session_id, request.request_id);
            let upstreams = {
                let state = state.read().await;
                state.upstreams()
            };
            if upstreams.iter().any(|config| config.publish)
                && let Err(error) = upstream::publish_namespace(
                    state.clone(),
                    upstreams,
                    namespace.clone(),
                    session_id,
                    request.request_id,
                )
                .await
            {
                log::warn!("session {session_id}: could not publish namespace upstream: {error}");
            }
            send.write_all(&control::encode_request_ok()).await?;
            notify_namespaces(&state, &namespace, false).await;

            let task_state = state.clone();
            let task_namespace = namespace.clone();
            tokio::spawn(async move {
                let _send = send;
                loop {
                    match reader.next().await {
                        Ok((control::NAMESPACE_DONE, _)) => {
                            log::info!("session {session_id}: NAMESPACE_DONE");
                        }
                        Ok((kind, _)) => {
                            log::warn!(
                                "session {session_id}: unexpected PUBLISH_NAMESPACE message {kind:#x}"
                            );
                        }
                        Err(_) => break,
                    }
                }
                upstream::close_namespace(&task_state, session_id, request.request_id).await;
                let removed = task_state
                    .write()
                    .await
                    .remove_namespace(&task_namespace, session_id);
                if removed {
                    notify_namespaces(&task_state, &task_namespace, true).await;
                }
            });
        }
        RequestAction::Publish => {
            let request = control::parse_publish(&payload)?;
            if reject_unauthorized(
                &mut send,
                &state,
                session_id,
                &request.parameters,
                Operation::Publish,
                &request.namespace,
                Some(&request.track),
            )
            .await?
            {
                return Ok(());
            }
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            log::info!(
                "session {session_id}: PUBLISH {} alias {}",
                track.label(),
                request.track_alias
            );
            {
                let mut aliases = aliases.lock().await;
                if aliases.contains_key(&request.track_alias) {
                    log::error!(
                        "session {session_id}: duplicate track alias {}",
                        request.track_alias
                    );
                    connection.close(5u32.into(), b"DUPLICATE_TRACK_ALIAS");
                    return Ok(());
                }
                aliases.insert(request.track_alias, track.clone());
            }
            let publish_request_id = request.request_id;
            let publish_control = Arc::new(Mutex::new(send));
            let first_publisher = state.write().await.add_publisher(
                track.clone(),
                Publisher {
                    session_id,
                    request_id: publish_request_id,
                    control: Some(publish_control.clone()),
                },
            );
            let object_timeout =
                timeout_parameter(&request.properties, params::OBJECT_DELIVERY_TIMEOUT);
            let subgroup_timeout =
                timeout_parameter(&request.properties, params::SUBGROUP_DELIVERY_TIMEOUT);
            state
                .write()
                .await
                .set_timeouts(&track, object_timeout, subgroup_timeout);
            state
                .write()
                .await
                .set_track_properties(&track, request.properties.clone());
            let upstreams = {
                let state = state.read().await;
                state.upstreams()
            };
            if upstreams.iter().any(|config| config.publish)
                && let Err(error) = upstream::publish_track(
                    state.clone(),
                    track.clone(),
                    session_id,
                    publish_request_id,
                    &request.properties,
                )
                .await
            {
                log::warn!(
                    "session {session_id}: could not publish {} upstream: {error}",
                    track.label()
                );
            }
            publish_control
                .lock()
                .await
                .write_all(&control::encode_request_ok())
                .await?;

            if first_publisher {
                announce_track(&state, &track, session_id).await;
            }

            let publish_state = state.clone();
            let publish_track = track.clone();
            tokio::spawn(async move {
                loop {
                    match reader.next().await {
                        Ok((control::PUBLISH_STATE_NOTIFY, payload)) => {
                            forward_publish_state(&publish_state, &publish_track, &payload).await;
                            upstream::forward_publish_state_upstream(
                                &publish_state,
                                session_id,
                                publish_request_id,
                                &payload,
                            )
                            .await;
                        }
                        Ok((control::PUBLISH_DONE, payload)) => {
                            let done = control::parse_publish_done(&payload).ok();
                            log::info!(
                                "session {session_id}: PUBLISH_DONE {}: {:?}",
                                publish_track.label(),
                                done
                            );
                            let status = done
                                .as_ref()
                                .map(|done| done.status_code)
                                .unwrap_or(control::publish_done_status::TRACK_ENDED);
                            let reason = done
                                .as_ref()
                                .map(|done| done.reason.as_bytes().to_vec())
                                .unwrap_or_default();
                            upstream::close_publish(
                                &publish_state,
                                session_id,
                                publish_request_id,
                                status,
                                &reason,
                            )
                            .await;
                            finish_track(
                                &publish_state,
                                &publish_track,
                                session_id,
                                publish_request_id,
                                status,
                                &reason,
                            )
                            .await;
                            break;
                        }
                        Ok((kind, _)) => {
                            log::warn!(
                                "session {session_id}: unexpected PUBLISH message {kind:#x}"
                            );
                        }
                        Err(_) => {
                            upstream::close_publish(
                                &publish_state,
                                session_id,
                                publish_request_id,
                                control::publish_done_status::TRACK_ENDED,
                                b"publisher disconnected",
                            )
                            .await;
                            finish_track(
                                &publish_state,
                                &publish_track,
                                session_id,
                                publish_request_id,
                                control::publish_done_status::TRACK_ENDED,
                                b"publisher disconnected",
                            )
                            .await;
                            break;
                        }
                    }
                }
                let _ = publish_control.lock().await.finish();
            });
        }
        RequestAction::Subscribe => {
            let request = control::parse_track_status(&payload)?;
            if reject_unauthorized(
                &mut send,
                &state,
                session_id,
                &request.parameters,
                Operation::Subscribe,
                &request.namespace,
                Some(&request.track),
            )
            .await?
            {
                return Ok(());
            }
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let track_alias = state.read().await.next_alias();
            let largest = state.read().await.track_status(&track).flatten();
            let object_timeout =
                timeout_parameter(&request.parameters, params::OBJECT_DELIVERY_TIMEOUT);
            let subgroup_timeout =
                timeout_parameter(&request.parameters, params::SUBGROUP_DELIVERY_TIMEOUT);
            let filter = FilterSet::from_parameters(&request.parameters, largest);
            if params::validate_range_filters(&filter.range_filters(), MAX_FILTER_RANGES).is_err() {
                send.write_all(&control::encode_request_error(
                    control::request_error_code::INVALID_FILTER,
                    0,
                    b"invalid filter",
                ))
                .await?;
                return Ok(());
            }
            let subscription_location = filter.location();
            let control = Arc::new(Mutex::new(send));
            let subscription = Subscription {
                session_id,
                request_id: request.request_id,
                track_alias,
                connection: connection.clone(),
                control: control.clone(),
                forward: true,
                filter,
                object_timeout,
                subgroup_timeout,
                subscriber_priority: uint8_parameter(
                    &request.parameters,
                    params::SUBSCRIBER_PRIORITY,
                )
                .unwrap_or(128),
                group_order: uint8_parameter(&request.parameters, params::GROUP_ORDER).unwrap_or(1),
            };
            let fill_parameters = request.parameters.iter().find_map(|entry| {
                if entry.kind == params::FILL_PARAMETERS
                    && let params::Value::Bytes(inner) = &entry.value
                {
                    params::parse_fill_parameters(inner).ok()
                } else {
                    None
                }
            });
            let mut used_upstream = false;
            let close_connection = connection.clone();
            let subscribe_state = state.clone();
            let subscribe_track = track.clone();
            let key = (session_id, request.request_id);
            let task_control = control.clone();
            tokio::spawn(async move {
                loop {
                    match reader.next().await {
                        Ok((control::REQUEST_UPDATE, payload)) => {
                            apply_request_update(&subscribe_state, &subscribe_track, key, &payload)
                                .await;
                            if let Err(error) = task_control
                                .lock()
                                .await
                                .write_all(&control::encode_request_ok())
                                .await
                            {
                                log::warn!("could not answer REQUEST_UPDATE: {error}");
                                break;
                            }
                        }
                        Ok((kind, _)) => {
                            log::error!(
                                "session {session_id}: unexpected SUBSCRIBE message {kind:#x}"
                            );
                            close_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let cleanup = {
                    let mut state = subscribe_state.write().await;
                    state.remove_subscription(&subscribe_track, key);
                    state.remove_pending_subscription(key);
                    if state.subscriptions_for(&subscribe_track).is_empty() {
                        state.upstream_connection_for_cleanup(&subscribe_track)
                    } else {
                        None
                    }
                };
                if let Some((upstream_session, upstream_connection)) = cleanup {
                    subscribe_state
                        .write()
                        .await
                        .remove_session(upstream_session);
                    upstream_connection.close(0u32.into(), b"no subscribers");
                }
                let _ = task_control.lock().await.finish();
            });

            let mut largest = state
                .write()
                .await
                .add_subscription(&track, subscription.clone());
            if largest.is_err() {
                match upstream::ensure_namespace_track(state.clone(), track.clone()).await {
                    Ok(()) => {
                        largest = state
                            .write()
                            .await
                            .add_subscription(&track, subscription.clone());
                    }
                    Err(error) => {
                        log::debug!(
                            "session {session_id}: namespace publisher {}: {error}",
                            track.label()
                        );
                    }
                }
            }
            let upstreams = {
                let state = state.read().await;
                state.upstreams()
            };
            if largest.is_err() && !upstreams.is_empty() {
                match tokio::time::timeout(
                    Duration::from_secs(5),
                    upstream::ensure_track(
                        state.clone(),
                        upstreams,
                        track.clone(),
                        &request.parameters,
                        false,
                    ),
                )
                .await
                {
                    Ok(Ok(())) => {
                        used_upstream = true;
                        largest = state
                            .write()
                            .await
                            .add_subscription(&track, subscription.clone());
                    }
                    Ok(Err(error)) => {
                        log::info!(
                            "session {session_id}: upstream {} rejected: {error}",
                            track.label()
                        );
                    }
                    Err(_) => {
                        log::warn!("session {session_id}: upstream {} timed out", track.label());
                    }
                }
            }
            match largest {
                Ok(_) => {}
                Err(error) => {
                    let rendezvous =
                        timeout_parameter(&request.parameters, params::RENDEZVOUS_TIMEOUT);
                    let namespace_known = state.read().await.has_namespace_for(&track);
                    if rendezvous.is_none() && !namespace_known {
                        log::warn!(
                            "session {session_id}: SUBSCRIBE {} rejected: {error}",
                            track.label()
                        );
                        control
                            .lock()
                            .await
                            .write_all(&control::encode_request_error(
                                control::request_error_code::DOES_NOT_EXIST,
                                0,
                                b"track not found",
                            ))
                            .await?;
                        let _ = control.lock().await.finish();
                        return Ok(());
                    }
                    state
                        .write()
                        .await
                        .add_pending_subscription(track.clone(), subscription);
                    if let Some(rendezvous) = rendezvous {
                        log::info!(
                            "session {session_id}: SUBSCRIBE {} waiting up to {:?}",
                            track.label(),
                            rendezvous
                        );
                        tokio::time::sleep(rendezvous.min(Duration::from_secs(10))).await;
                        let waiting = {
                            let mut state = state.write().await;
                            if state.has_publisher(&track) {
                                false
                            } else {
                                state.remove_pending_subscription(key)
                            }
                        };
                        if waiting {
                            control
                                .lock()
                                .await
                                .write_all(&control::encode_request_error(
                                    control::request_error_code::TIMEOUT,
                                    0,
                                    b"no publisher",
                                ))
                                .await?;
                            let _ = control.lock().await.finish();
                        }
                        return Ok(());
                    }
                    log::info!(
                        "session {session_id}: SUBSCRIBE {} held for a publisher",
                        track.label()
                    );
                    return Ok(());
                }
            };
            let track_properties = state.read().await.track_properties(&track);
            let track_timeout = state.read().await.track_object_timeout(&track);
            let effective_object_timeout = min_timeout(object_timeout, track_timeout);
            if used_upstream && let Some(fill) = &fill_parameters {
                let upstreams = {
                    let state = state.read().await;
                    state.upstreams()
                };
                if !upstreams.is_empty()
                    && let Err(error) = upstream::fill_cache(
                        state.clone(),
                        upstreams,
                        &track,
                        fill,
                        subscription_location,
                    )
                    .await
                {
                    log::warn!(
                        "session {session_id}: could not fill {} from upstream: {error}",
                        track.label()
                    );
                }
            }
            let largest = state.read().await.track_status(&track).flatten();
            log::info!(
                "session {session_id}: SUBSCRIBE {} alias {}",
                track.label(),
                track_alias
            );
            control
                .lock()
                .await
                .write_all(&control::encode_subscribe_ok_with_largest_and_properties(
                    track_alias,
                    largest,
                    &track_properties,
                ))
                .await?;

            if let Some(fill_parameters) = fill_parameters {
                let fill_state = state.clone();
                let fill_track = track.clone();
                let fill_connection = connection.clone();
                let fill_request_id = request.request_id;
                tokio::spawn(async move {
                    send_fill_stream(
                        fill_state,
                        fill_track,
                        fill_connection,
                        fill_request_id,
                        fill_parameters,
                        subscription_location,
                        effective_object_timeout,
                    )
                    .await;
                });
            }
        }
        RequestAction::SubscribeNamespace => {
            handle_subscribe_namespace(send, reader, payload, session_id, connection, state)
                .await?;
        }
        RequestAction::SubscribeTracks => {
            handle_subscribe_tracks(send, reader, payload, session_id, connection, state).await?;
        }
        RequestAction::TrackStatus => {
            let request = control::parse_track_status(&payload)?;
            if reject_unauthorized(
                &mut send,
                &state,
                session_id,
                &request.parameters,
                Operation::Subscribe,
                &request.namespace,
                Some(&request.track),
            )
            .await?
            {
                return Ok(());
            }
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let (status, properties) = {
                let state = state.read().await;
                (state.track_status(&track), state.track_properties(&track))
            };
            log::info!(
                "session {session_id}: TRACK_STATUS {} -> {:?}",
                track.label(),
                status
            );
            match status {
                Some(largest) => {
                    send.write_all(&control::encode_request_ok_largest_and_properties(
                        largest,
                        &properties,
                    ))
                    .await?;
                }
                None => {
                    let upstreams = {
                        let state = state.read().await;
                        state.upstreams()
                    };
                    if !upstreams.is_empty() {
                        return upstream::track_status(upstreams, &track, &mut send).await;
                    }
                    send.write_all(&control::encode_request_error(
                        control::request_error_code::DOES_NOT_EXIST,
                        0,
                        b"track not found",
                    ))
                    .await?;
                }
            }
        }
        RequestAction::Fetch => {
            let request = control::parse_fetch(&payload)?;
            if reject_unauthorized(
                &mut send,
                &state,
                session_id,
                &request.parameters,
                Operation::Subscribe,
                &request.namespace,
                Some(&request.track),
            )
            .await?
            {
                return Ok(());
            }
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let filter = request
                .parameters
                .iter()
                .find_map(control::location_filter_from_entry);
            let range_filter = FilterSet::from_parameters(&request.parameters, None);
            if params::validate_range_filters(&range_filter.range_filters(), MAX_FILTER_RANGES)
                .is_err()
            {
                send.write_all(&control::encode_request_error(
                    control::request_error_code::INVALID_FILTER,
                    0,
                    b"invalid filter",
                ))
                .await?;
                return Ok(());
            }
            let result = state.read().await.fetch(&track, filter.as_ref());
            let Some(result) = result else {
                let upstreams = {
                    let state = state.read().await;
                    state.upstreams()
                };
                if !upstreams.is_empty() {
                    return upstream::fetch_track(
                        upstreams,
                        &track,
                        &request.parameters,
                        &mut send,
                        &connection,
                    )
                    .await;
                }
                send.write_all(&control::encode_request_error(
                    control::request_error_code::DOES_NOT_EXIST,
                    0,
                    b"track not found",
                ))
                .await?;
                return Ok(());
            };
            let track_properties = state.read().await.track_properties(&track);
            let filter_set = FilterSet::from_parameters(&request.parameters, result.largest);
            let objects: Vec<CachedObject> = result
                .objects
                .into_iter()
                .filter(|object| filter_set.matches_cached_ranges(object))
                .collect();
            let end = objects
                .last()
                .map(|object| (object.group, object.object))
                .or(result.largest)
                .unwrap_or((0, 0));
            log::info!(
                "session {session_id}: FETCH {} -> {} objects, end {}:{}",
                track.label(),
                objects.len(),
                end.0,
                end.1
            );
            let fetch_ok = control::encode_fetch_ok(
                result.end_of_track,
                end.0,
                end.1,
                &[],
                &track_properties,
            )?;
            send.write_all(&fetch_ok).await?;

            let mut bytes = fetch::encode_fetch_header(request.request_id);
            let mut previous = None;
            for object in objects {
                let input = fetch::FetchObjectInput {
                    group_id: object.group,
                    object_id: object.object,
                    subgroup_id: object.subgroup_id,
                    publisher_priority: object.priority,
                    properties: &object.properties,
                    payload: &object.payload,
                    datagram: object.datagram,
                };
                match fetch::encode_fetch_object(input, previous.as_ref(), false) {
                    Ok((encoded, context)) => {
                        bytes.extend_from_slice(&encoded);
                        previous = Some(context);
                    }
                    Err(error) => {
                        log::warn!("could not encode cached object: {error}");
                        break;
                    }
                }
            }
            let mut stream = connection.open_uni().await?;
            stream.write_all(&bytes).await?;
            stream.finish()?;
        }
        RequestAction::RejectNotSupported => {
            log::info!("session {session_id}: unsupported request {kind:#x}");
            send.write_all(&control::encode_request_error(
                control::request_error_code::NOT_SUPPORTED,
                0,
                b"not supported",
            ))
            .await?;
        }
        RequestAction::CloseSession => {
            log::error!("session {session_id}: {kind:#x} is not a request-first message");
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        }
    }

    Ok(())
}

fn namespace_matches_prefix(namespace: &[Vec<u8>], prefix: &[Vec<u8>]) -> bool {
    prefix.len() <= namespace.len()
        && namespace
            .iter()
            .zip(prefix)
            .all(|(field, prefix)| field == prefix)
}

fn prefixes_overlap(first: &[Vec<u8>], second: &[Vec<u8>]) -> bool {
    namespace_matches_prefix(first, second) || namespace_matches_prefix(second, first)
}

fn namespace_suffix<'a>(namespace: &'a [Vec<u8>], prefix: &[Vec<u8>]) -> Vec<&'a [u8]> {
    namespace[prefix.len()..]
        .iter()
        .map(|field| field.as_slice())
        .collect()
}

async fn notify_namespaces(state: &Shared, namespace: &[Vec<u8>], done: bool) {
    let subscriptions = state.read().await.namespace_subscriptions();
    for subscription in subscriptions {
        if !namespace_matches_prefix(namespace, &subscription.prefix) {
            continue;
        }
        let suffix = namespace_suffix(namespace, &subscription.prefix);
        let message = if done {
            control::encode_namespace_done(&suffix)
        } else {
            control::encode_namespace(&suffix)
        };
        let mut send = subscription.control.lock().await;
        if let Err(error) = send.write_all(&message).await {
            log::warn!("could not send namespace update: {error}");
        }
    }
}

async fn handle_subscribe_namespace(
    mut send: SendStream,
    mut reader: MessageReader,
    payload: Vec<u8>,
    session_id: SessionId,
    connection: Connection,
    state: Shared,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let request = control::parse_namespace_request(&payload)?;
    if reject_unauthorized(
        &mut send,
        &state,
        session_id,
        &request.parameters,
        Operation::Subscribe,
        &request.namespace,
        None,
    )
    .await?
    {
        return Ok(());
    }
    let prefix = request.namespace.clone();
    let control = Arc::new(Mutex::new(send));
    let existing = state.read().await.namespace_subscriptions();
    if existing.iter().any(|subscription| {
        subscription.session_id == session_id && prefixes_overlap(&subscription.prefix, &prefix)
    }) {
        control
            .lock()
            .await
            .write_all(&control::encode_request_error(
                control::request_error_code::PREFIX_OVERLAP,
                0,
                b"namespace prefix overlaps",
            ))
            .await?;
        return Ok(());
    }
    control
        .lock()
        .await
        .write_all(&control::encode_request_ok())
        .await?;

    let namespaces = state.read().await.known_namespaces();
    for namespace in namespaces {
        if namespace_matches_prefix(&namespace, &prefix) {
            let suffix = namespace_suffix(&namespace, &prefix);
            control
                .lock()
                .await
                .write_all(&control::encode_namespace(&suffix))
                .await?;
        }
    }
    log::info!(
        "session {session_id}: SUBSCRIBE_NAMESPACE prefix {:?}",
        prefix
            .iter()
            .map(|field| String::from_utf8_lossy(field).into_owned())
            .collect::<Vec<_>>()
    );

    let key = (session_id, request.request_id);
    state
        .write()
        .await
        .add_namespace_subscription(NamespaceSubscription {
            session_id,
            request_id: request.request_id,
            prefix: prefix.clone(),
            control: control.clone(),
        });

    let upstreams = {
        let state = state.read().await;
        state.upstreams()
    };
    if !upstreams.is_empty() {
        upstream::forward_namespace(upstreams, prefix.clone(), control.clone());
    }

    let task_state = state.clone();
    tokio::spawn(async move {
        if let Ok((kind, _)) = reader.next().await {
            log::error!("session {session_id}: unexpected SUBSCRIBE_NAMESPACE message {kind:#x}");
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        }
        task_state.write().await.remove_namespace_subscription(key);
    });
    Ok(())
}

async fn record_request(state: &Shared, session_id: SessionId, request_id: u64) -> bool {
    let seen = {
        state
            .read()
            .await
            .sessions
            .get(&session_id)
            .map(|handle| handle.seen_requests.clone())
    };
    let Some(seen) = seen else {
        return false;
    };
    seen.lock().await.insert(request_id)
}

async fn apply_request_update(
    state: &Shared,
    track: &TrackName,
    key: (SessionId, u64),
    payload: &[u8],
) {
    let Ok(update) = control::parse_request_update(payload) else {
        return;
    };
    let mut forward = None;
    let mut priority = None;
    let mut group_order = None;
    for entry in update.parameters {
        match (entry.kind, entry.value) {
            (params::FORWARD, params::Value::Uint8(value)) => {
                forward = Some(value != 0);
            }
            (params::SUBSCRIBER_PRIORITY, params::Value::Uint8(value)) => {
                priority = Some(value);
            }
            (params::GROUP_ORDER, params::Value::Uint8(value)) => {
                group_order = Some(value);
            }
            (kind, _) => {
                log::debug!("REQUEST_UPDATE parameter {kind:#x} is not applied");
            }
        }
    }
    state
        .write()
        .await
        .update_subscription(track, key, forward, priority, group_order);

    let mut forwarded = Vec::new();
    if let Some(forward) = forward {
        forwarded.push(params::Entry {
            kind: params::FORWARD,
            value: params::Value::Uint8(u8::from(forward)),
        });
    }
    if let Some(priority) = priority {
        forwarded.push(params::Entry {
            kind: params::SUBSCRIBER_PRIORITY,
            value: params::Value::Uint8(priority),
        });
    }
    if let Some(group_order) = group_order {
        forwarded.push(params::Entry {
            kind: params::GROUP_ORDER,
            value: params::Value::Uint8(group_order),
        });
    }
    if forwarded.is_empty() {
        return;
    }
    let publishers = state.read().await.publishers_for(track);
    for publisher in publishers {
        let Some(control) = publisher.control else {
            continue;
        };
        let Ok(message) =
            control::encode_request_update_with_parameters(publisher.request_id, &forwarded)
        else {
            continue;
        };
        if let Err(error) = control.lock().await.write_all(&message).await {
            log::warn!(
                "could not forward REQUEST_UPDATE to session {}: {error}",
                publisher.session_id
            );
        }
    }
}

pub(crate) async fn announce_track(
    state: &Shared,
    track: &TrackName,
    publisher_session: SessionId,
) {
    // Release SUBSCRIBE requests that were waiting for this track.
    let pending = state.write().await.take_pending_subscriptions(track);
    let track_properties = state.read().await.track_properties(track);
    for (pending_track, subscription) in pending {
        let key = (subscription.session_id, subscription.request_id);
        let control = subscription.control.clone();
        match state
            .write()
            .await
            .add_subscription(&pending_track, subscription.clone())
        {
            Ok(largest) => {
                let message = control::encode_subscribe_ok_with_largest_and_properties(
                    subscription.track_alias,
                    largest,
                    &track_properties,
                );
                if let Err(error) = control.lock().await.write_all(&message).await {
                    log::warn!(
                        "session {}: could not release held SUBSCRIBE {}: {error}",
                        subscription.session_id,
                        pending_track.label()
                    );
                    state.write().await.remove_subscription(&pending_track, key);
                } else {
                    log::info!(
                        "session {}: released held SUBSCRIBE {}",
                        subscription.session_id,
                        pending_track.label()
                    );
                }
            }
            Err(error) => {
                log::warn!(
                    "session {}: could not release held SUBSCRIBE {}: {error}",
                    subscription.session_id,
                    pending_track.label()
                );
            }
        }
    }

    let track_subscriptions = state.read().await.track_subscriptions_for(track);
    for subscription in track_subscriptions {
        if let Err(error) = push_publish(
            state,
            &subscription.connection,
            subscription.session_id,
            track,
            &subscription.parameters,
        )
        .await
        {
            log::warn!(
                "session {publisher_session}: could not push new track {}: {error}",
                track.label()
            );
        }
    }
}

async fn push_publish(
    state: &Shared,
    connection: &Connection,
    session_id: SessionId,
    track: &TrackName,
    parameters: &[params::Entry],
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (publish_send, publish_recv) = connection.open_bi().await?;
    let (request_id, track_alias, largest, properties) = {
        let state = state.read().await;
        (
            state.next_server_request(session_id).unwrap_or(1),
            state.next_alias(),
            state.track_status(track).flatten(),
            state.track_properties(track),
        )
    };
    let namespace: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let publish = control::encode_publish_with_properties(
        request_id,
        &namespace,
        &track.track,
        track_alias,
        &properties,
    )?;
    let mut publish_send = publish_send;
    publish_send.write_all(&publish).await?;

    let filter = FilterSet::from_parameters(parameters, largest);
    let control = Arc::new(Mutex::new(publish_send));
    let subscription = Subscription {
        session_id,
        request_id,
        track_alias,
        connection: connection.clone(),
        control: control.clone(),
        forward: true,
        filter,
        object_timeout: timeout_parameter(parameters, params::OBJECT_DELIVERY_TIMEOUT),
        subgroup_timeout: timeout_parameter(parameters, params::SUBGROUP_DELIVERY_TIMEOUT),
        subscriber_priority: uint8_parameter(parameters, params::SUBSCRIBER_PRIORITY)
            .unwrap_or(128),
        group_order: uint8_parameter(parameters, params::GROUP_ORDER).unwrap_or(1),
    };
    if let Err(error) = state.write().await.add_subscription(track, subscription) {
        return Err(format!(
            "could not register pushed PUBLISH {}: {error}",
            track.label()
        )
        .into());
    }

    let task_state = state.clone();
    let task_track = track.clone();
    let close_connection = connection.clone();
    let key = (session_id, request_id);
    let mut publish_reader = MessageReader::new(publish_recv);
    tokio::spawn(async move {
        loop {
            match publish_reader.next().await {
                Ok((control::REQUEST_OK, _)) => {
                    log::info!(
                        "session {session_id}: pushed PUBLISH {} accepted",
                        task_track.label()
                    );
                }
                Ok((control::REQUEST_UPDATE, payload)) => {
                    apply_request_update(&task_state, &task_track, key, &payload).await;
                    if let Err(error) = control
                        .lock()
                        .await
                        .write_all(&control::encode_request_ok())
                        .await
                    {
                        log::warn!("could not answer pushed PUBLISH update: {error}");
                        break;
                    }
                }
                Ok((control::REQUEST_ERROR, payload)) => {
                    log::warn!(
                        "session {session_id}: pushed PUBLISH {} rejected: {:?}",
                        task_track.label(),
                        control::parse_request_error(&payload).ok()
                    );
                    break;
                }
                Ok((kind, _)) => {
                    log::error!(
                        "session {session_id}: unexpected pushed PUBLISH message {kind:#x}"
                    );
                    close_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                    break;
                }
                Err(_) => break,
            }
        }
        task_state
            .write()
            .await
            .remove_subscription(&task_track, key);
    });
    Ok(())
}

async fn handle_subscribe_tracks(
    mut send: SendStream,
    mut reader: MessageReader,
    payload: Vec<u8>,
    session_id: SessionId,
    connection: Connection,
    state: Shared,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let request = control::parse_namespace_request(&payload)?;
    if reject_unauthorized(
        &mut send,
        &state,
        session_id,
        &request.parameters,
        Operation::Subscribe,
        &request.namespace,
        None,
    )
    .await?
    {
        return Ok(());
    }
    let prefix = request.namespace.clone();
    log::info!(
        "session {session_id}: SUBSCRIBE_TRACKS prefix {:?}",
        prefix
            .iter()
            .map(|field| String::from_utf8_lossy(field).into_owned())
            .collect::<Vec<_>>()
    );
    let overlap = state
        .read()
        .await
        .track_subscriptions
        .values()
        .any(|subscription| {
            subscription.session_id == session_id && prefixes_overlap(&subscription.prefix, &prefix)
        });
    if overlap {
        send.write_all(&control::encode_request_error(
            control::request_error_code::PREFIX_OVERLAP,
            0,
            b"track prefix overlaps",
        ))
        .await?;
        return Ok(());
    }
    let track_filter = FilterSet::from_parameters(&request.parameters, None);
    if params::validate_range_filters(&track_filter.range_filters(), MAX_FILTER_RANGES).is_err() {
        send.write_all(&control::encode_request_error(
            control::request_error_code::INVALID_FILTER,
            0,
            b"invalid filter",
        ))
        .await?;
        return Ok(());
    }
    send.write_all(&control::encode_request_ok()).await?;
    let tracks = state.read().await.tracks_for_prefix(&prefix);
    for track in tracks {
        let (has_publisher, properties) = {
            let state = state.read().await;
            (state.has_publisher(&track), state.track_properties(&track))
        };
        if !track_filter.matches_track_properties(&properties) {
            continue;
        }
        if !has_publisher {
            log::info!("session {session_id}: PUBLISH_SKIPPED {}", track.label());
            let suffix = namespace_suffix(&track.namespace, &prefix);
            send.write_all(&control::encode_publish_skipped(&suffix, &track.track))
                .await?;
            continue;
        }
        if let Err(error) =
            push_publish(&state, &connection, session_id, &track, &request.parameters).await
        {
            log::warn!(
                "session {session_id}: could not push {}: {error}",
                track.label()
            );
        }
    }

    let control = Arc::new(Mutex::new(send));
    state
        .write()
        .await
        .add_track_subscription(TrackSubscription {
            session_id,
            request_id: request.request_id,
            prefix: prefix.clone(),
            parameters: request.parameters.clone(),
            connection: connection.clone(),
        });

    let upstreams = {
        let state = state.read().await;
        state.upstreams()
    };
    if !upstreams.is_empty() {
        upstream::forward_subscribe_tracks(state.clone(), upstreams, prefix, control.clone());
    }

    let task_state = state.clone();
    let task_control = control.clone();
    let key = (session_id, request.request_id);
    tokio::spawn(async move {
        if let Ok((kind, _)) = reader.next().await {
            log::error!("session {session_id}: unexpected SUBSCRIBE_TRACKS message {kind:#x}");
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        }
        task_state.write().await.remove_track_subscription(key);
        let _ = task_control.lock().await.finish();
    });
    Ok(())
}

async fn send_fill_stream(
    state: Shared,
    track: TrackName,
    connection: Connection,
    request_id: u64,
    parameters: Vec<params::Entry>,
    inherited_location: Option<control::LocationFilter>,
    object_timeout: Option<Duration>,
) {
    let location = parameters
        .iter()
        .find_map(control::location_filter_from_entry)
        .or(inherited_location);
    let result = state.read().await.fetch(&track, location.as_ref());
    let Some(result) = result else {
        return;
    };
    let filter = FilterSet::from_parameters(&parameters, result.largest);
    let objects: Vec<CachedObject> = result
        .objects
        .into_iter()
        .filter(|object| !object.is_expired(object_timeout) && filter.matches_cached_ranges(object))
        .collect();
    log::info!(
        "fill {} request {request_id}: {} objects",
        track.label(),
        objects.len()
    );

    let mut bytes = fetch::encode_fetch_header(request_id);
    let mut previous = None;
    for object in objects {
        let input = fetch::FetchObjectInput {
            group_id: object.group,
            object_id: object.object,
            subgroup_id: object.subgroup_id,
            publisher_priority: object.priority,
            properties: &object.properties,
            payload: &object.payload,
            datagram: object.datagram,
        };
        match fetch::encode_fetch_object(input, previous.as_ref(), false) {
            Ok((encoded, context)) => {
                bytes.extend_from_slice(&encoded);
                previous = Some(context);
            }
            Err(error) => {
                log::warn!("could not encode fill object: {error}");
                break;
            }
        }
    }

    match connection.open_uni().await {
        Ok(mut send) => {
            if let Err(error) = send.write_all(&bytes).await {
                log::warn!("could not write fill stream: {error}");
            }
            let _ = send.finish();
        }
        Err(error) => log::warn!("could not open fill stream: {error}"),
    }
}

pub(crate) async fn forward_publish_state(state: &Shared, track: &TrackName, payload: &[u8]) {
    let parameters = match control::parse_publish_state_notify(payload) {
        Ok(parameters) => parameters,
        Err(error) => {
            log::warn!("invalid PUBLISH_STATE_NOTIFY: {error}");
            return;
        }
    };
    let message = match control::encode_publish_state_notify(&parameters) {
        Ok(message) => message,
        Err(error) => {
            log::warn!("could not encode PUBLISH_STATE_NOTIFY: {error}");
            return;
        }
    };
    let subscriptions = state.read().await.subscriptions_for(track);
    for subscription in subscriptions {
        let mut send = subscription.control.lock().await;
        if let Err(error) = send.write_all(&message).await {
            log::warn!("could not forward PUBLISH_STATE_NOTIFY: {error}");
        }
    }
}

/// Marks a track ended and tells every subscriber with PUBLISH_DONE.
pub(crate) async fn finish_track(
    state: &Shared,
    track: &TrackName,
    session_id: SessionId,
    request_id: u64,
    status: u64,
    reason: &[u8],
) {
    let subscriptions = state
        .write()
        .await
        .end_publish(track, session_id, request_id);
    send_publish_done_to(subscriptions, status, reason).await;
}

pub(crate) async fn send_publish_done_to(
    subscriptions: Vec<Subscription>,
    status: u64,
    reason: &[u8],
) {
    let message = control::encode_publish_done(status, u64::MAX, reason);
    for subscription in subscriptions {
        let mut send = subscription.control.lock().await;
        if let Err(error) = send.write_all(&message).await {
            log::warn!("could not forward PUBLISH_DONE: {error}");
        }
        let _ = send.finish();
    }
}

pub(crate) async fn forward_data_stream(
    mut stream: RecvStream,
    aliases: Arc<Mutex<HashMap<u64, TrackName>>>,
    state: Shared,
    connection: Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if stream.is_0rtt() {
        // Reading 0-RTT object data before authentication would risk caching
        // or forwarding a replayed object. Wait for the handshake first; a
        // rejected early-data stream is closed by QUIC and reads no bytes.
        log::info!("data stream: waiting for 0-RTT authentication");
        if let Err(error) = connection.authenticated().await {
            log::warn!("discarding 0-RTT data stream: {error}");
            return Ok(());
        }
    }
    let mut buffer = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk).await? {
            Some(n) if n > 0 => {
                buffer.extend_from_slice(&chunk[..n]);
                if buffer.len() > 8 * 1024 * 1024 {
                    return Err("data stream exceeds 8 MiB".into());
                }
            }
            _ => break,
        }
    }
    if buffer.is_empty() {
        return Ok(());
    }

    let (kind, _) = varint::get(&buffer)?;
    if data::is_padding_stream(kind) {
        log::debug!("padding stream ignored");
        return Ok(());
    }
    let (header, header_len) = match data::parse_subgroup_header(&buffer) {
        Ok(parsed) => parsed,
        Err(moqumoqu::DecodeError::Invalid) => {
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            return Err("invalid subgroup header".into());
        }
        Err(_) => return Ok(()),
    };

    let track = aliases.lock().await.get(&header.track_alias).cloned();
    let Some(track) = track else {
        log::warn!("data stream for unknown track alias {}", header.track_alias);
        return Ok(());
    };

    // Parse complete objects for the cache. The raw bytes are still forwarded
    // unchanged, so object-ID deltas, properties and payloads stay intact.
    let mut cached = Vec::new();
    let mut offset = header_len;
    let mut previous = None;
    let mut first_object_id = None;
    while offset < buffer.len() {
        let Ok((object, used)) =
            data::parse_object(&buffer[offset..], previous, header.has_properties)
        else {
            break;
        };
        if first_object_id.is_none() {
            first_object_id = Some(object.object_id);
        }
        if let Some(payload) = object.payload
            && let Ok(properties) = params::encode_properties(&object.properties)
        {
            let subgroup_id =
                header.resolved_subgroup_id(first_object_id.unwrap_or(object.object_id));
            cached.push(CachedObject {
                group: header.group_id,
                object: object.object_id,
                subgroup_id: Some(subgroup_id),
                priority: header.publisher_priority.unwrap_or(128),
                properties: Bytes::from(properties),
                payload: Bytes::copy_from_slice(payload),
                datagram: false,
                received_at: std::time::Instant::now(),
            });
        }
        previous = Some(object.object_id);
        offset += used;
    }
    let object_count = cached.len();
    let mut fresh = Vec::with_capacity(cached.len());
    if !cached.is_empty() {
        let mut state = state.write().await;
        for object in cached {
            if state.mark_object(&track, object.group, object.object) {
                state.cache_object(&track, object.clone());
                fresh.push(object);
            }
        }
    }
    let deduped = fresh.len() != object_count;
    let cached = fresh;

    let (subscriptions, upstream_publishes, track_timeout, track_subgroup_timeout) = {
        let state = state.read().await;
        (
            state.subscriptions_for(&track),
            state.upstream_publishes_for(&track),
            state.track_object_timeout(&track),
            state.track_subgroup_timeout(&track),
        )
    };
    if subscriptions.is_empty() && upstream_publishes.is_empty() {
        return Ok(());
    }

    for subscription in subscriptions {
        if !subscription.forward {
            continue;
        }
        let timeout = min_timeout(subscription.object_timeout, track_timeout);
        let matched: Vec<&CachedObject> = cached
            .iter()
            .filter(|object| {
                if object.is_expired(timeout) {
                    return false;
                }
                let properties = params::parse_properties(&object.properties).unwrap_or_default();
                subscription.filter.matches(
                    object.group,
                    object.object,
                    object.subgroup_id,
                    object.priority,
                    &properties,
                )
            })
            .collect();
        if matched.is_empty() {
            continue;
        }

        let out = encode_subgroup_for(
            header,
            subscription.track_alias,
            &matched,
            &cached,
            deduped,
            Some(&buffer[header_len..]),
        );
        let subgroup_timeout = min_timeout(subscription.subgroup_timeout, track_subgroup_timeout);
        tokio::spawn(forward_subgroup_to(
            subscription.connection,
            out,
            subgroup_timeout,
        ));
    }

    if !upstream_publishes.is_empty() {
        let all: Vec<&CachedObject> = cached.iter().collect();
        for publish in upstream_publishes {
            if !publish.forward {
                continue;
            }
            let out = encode_subgroup_for(
                header,
                publish.track_alias,
                &all,
                &cached,
                deduped,
                Some(&buffer[header_len..]),
            );
            tokio::spawn(forward_subgroup_to(
                publish.connection,
                out,
                track_subgroup_timeout,
            ));
        }
    }
    Ok(())
}

fn encode_subgroup_for(
    header: data::SubgroupHeader,
    alias: u64,
    objects: &[&CachedObject],
    all_objects: &[CachedObject],
    deduped: bool,
    raw_objects: Option<&[u8]>,
) -> Vec<u8> {
    // The common case has no filter, timeout or duplicate removal. The only
    // changed field is the Track Alias, so the object bytes can be copied
    // verbatim instead of being parsed and re-encoded.
    if !deduped
        && objects.len() == all_objects.len()
        && let Some(raw) = raw_objects
    {
        let mut out = data::encode_subgroup_header_for(&header, alias);
        out.extend_from_slice(raw);
        return out;
    }

    let mut out_header = header;
    out_header.end_of_group = header.end_of_group && !deduped && objects.len() == all_objects.len();
    out_header.first_object = header.first_object
        && !deduped
        && objects.first().map(|object| object.object)
            == all_objects.first().map(|object| object.object);
    if out_header.subgroup_id_mode == data::SubgroupIdMode::FirstObject
        && objects.first().map(|object| object.object)
            != all_objects.first().map(|object| object.object)
    {
        let original = header
            .resolved_subgroup_id(all_objects.first().map(|object| object.object).unwrap_or(0));
        out_header.subgroup_id_mode = data::SubgroupIdMode::Explicit;
        out_header.subgroup_id = Some(original);
    }

    let mut out = data::encode_subgroup_header_for(&out_header, alias);
    let mut previous: Option<u64> = None;
    for object in objects {
        let delta = match previous {
            None => object.object,
            Some(previous) => object
                .object
                .checked_sub(previous)
                .and_then(|delta| delta.checked_sub(1))
                .unwrap_or(0),
        };
        if header.has_properties {
            out.extend(data::encode_object_with_properties(
                delta,
                &object.properties,
                &object.payload,
            ));
        } else {
            out.extend(data::encode_object(delta, &object.payload));
        }
        previous = Some(object.object);
    }
    out
}

async fn forward_subgroup_to(
    connection: Connection,
    bytes: Vec<u8>,
    subgroup_timeout: Option<Duration>,
) {
    let opened = tokio::time::timeout(Duration::from_secs(1), connection.open_uni()).await;
    let Ok(Ok(mut send)) = opened else {
        return;
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), send.write_all(&bytes)).await;
    if send.finish().is_err() {
        return;
    }
    if let Some(timeout) = subgroup_timeout {
        let stopped = send.stopped();
        if tokio::time::timeout(timeout, stopped).await.is_err() {
            let _ = send.reset(noq::VarInt::from_u32(2));
        }
    }
}

pub(crate) async fn forward_datagram(
    data: &[u8],
    aliases: &Arc<Mutex<HashMap<u64, TrackName>>>,
    state: &Shared,
    connection: &Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if data::is_padding_datagram(data) {
        log::debug!("padding datagram ignored");
        return Ok(());
    }
    let (parsed, _) = match datagram::parse_datagram(data) {
        Ok(parsed) => parsed,
        Err(moqumoqu::DecodeError::Invalid) => {
            connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            return Err("invalid datagram".into());
        }
        Err(_) => return Ok(()),
    };

    let (kind, a) = varint::get(data)?;
    let (upstream_alias, b) = varint::get(&data[a..])?;
    let track = aliases.lock().await.get(&upstream_alias).cloned();
    let Some(track) = track else {
        log::warn!("datagram for unknown track alias {upstream_alias}");
        return Ok(());
    };
    if !state
        .write()
        .await
        .mark_object(&track, parsed.group_id, parsed.object_id)
    {
        log::debug!(
            "duplicate datagram {}:{} ignored",
            parsed.group_id,
            parsed.object_id
        );
        return Ok(());
    }
    let received_at = std::time::Instant::now();
    if let Some(payload) = parsed.payload
        && let Ok(properties) = params::encode_properties(&parsed.properties)
    {
        let object = CachedObject {
            group: parsed.group_id,
            object: parsed.object_id,
            subgroup_id: None,
            priority: parsed.publisher_priority.unwrap_or(128),
            properties: Bytes::from(properties),
            payload: Bytes::copy_from_slice(payload),
            datagram: true,
            received_at,
        };
        state.write().await.cache_object(&track, object);
    }
    let (subscriptions, upstream_publishes, track_timeout) = {
        let state = state.read().await;
        (
            state.subscriptions_for(&track),
            state.upstream_publishes_for(&track),
            state.track_object_timeout(&track),
        )
    };
    if subscriptions.is_empty() && upstream_publishes.is_empty() {
        return Ok(());
    }

    let rest = &data[a + b..];
    for subscription in subscriptions {
        let timeout = min_timeout(subscription.object_timeout, track_timeout);
        if timeout.is_some_and(|timeout| !timeout.is_zero() && received_at.elapsed() > timeout) {
            continue;
        }
        if !subscription.forward
            || !subscription.filter.matches(
                parsed.group_id,
                parsed.object_id,
                None,
                parsed.publisher_priority.unwrap_or(128),
                &parsed.properties,
            )
        {
            continue;
        }
        let mut out = Vec::with_capacity(data.len() + 4);
        varint::put(&mut out, kind);
        varint::put(&mut out, subscription.track_alias);
        out.extend_from_slice(rest);
        if let Err(error) = subscription.connection.send_datagram(out.into()) {
            log::warn!("could not forward datagram: {error}");
        }
    }

    for publish in upstream_publishes {
        if !publish.forward {
            continue;
        }
        let mut out = Vec::with_capacity(data.len() + 4);
        varint::put(&mut out, kind);
        varint::put(&mut out, publish.track_alias);
        out.extend_from_slice(rest);
        if let Err(error) = publish.connection.send_datagram(out.into()) {
            log::warn!("could not forward datagram upstream: {error}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_dispatch_classifies_known_and_unknown() {
        assert_eq!(
            classify_request(control::PUBLISH_NAMESPACE),
            RequestAction::PublishNamespace
        );
        assert_eq!(classify_request(control::PUBLISH), RequestAction::Publish);
        assert_eq!(
            classify_request(control::SUBSCRIBE),
            RequestAction::Subscribe
        );
        assert_eq!(
            classify_request(control::TRACK_STATUS),
            RequestAction::TrackStatus
        );
        assert_eq!(classify_request(control::FETCH), RequestAction::Fetch);
        assert_eq!(
            classify_request(control::SUBSCRIBE_NAMESPACE),
            RequestAction::SubscribeNamespace
        );
        assert_eq!(
            classify_request(control::SUBSCRIBE_TRACKS),
            RequestAction::SubscribeTracks
        );
        assert_eq!(
            classify_request(control::SUBSCRIBE_OK),
            RequestAction::CloseSession
        );
        assert_eq!(classify_request(0x99), RequestAction::CloseSession);
    }
    #[test]
    fn namespace_prefixes_overlap_in_either_direction() {
        assert!(prefixes_overlap(
            &[b"a".to_vec()],
            &[b"a".to_vec(), b"b".to_vec()]
        ));
        assert!(prefixes_overlap(
            &[b"a".to_vec(), b"b".to_vec()],
            &[b"a".to_vec()]
        ));
        assert!(!prefixes_overlap(&[b"a".to_vec()], &[b"b".to_vec()]));
    }
}
