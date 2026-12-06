//! Per-connection MOQT session handling and object forwarding.

use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;

use bytes::Bytes;
use moqumoqu::{control, data, datagram, fetch, params, varint};
use noq::{Connection, RecvStream, SendStream};
use tokio::sync::Mutex;

use crate::cache::CachedObject;
use crate::state::{Publisher, SessionHandle, SessionId, Shared, Subscription, TrackName};

/// Reads complete control messages while preserving any bytes that belong to
/// the next message.
struct MessageReader {
    recv: RecvStream,
    buffer: Vec<u8>,
}

impl MessageReader {
    fn new(recv: RecvStream) -> Self {
        Self {
            recv,
            buffer: Vec::new(),
        }
    }

    async fn next(&mut self) -> Result<(u64, Vec<u8>), Box<dyn Error + Send + Sync>> {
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
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let session_id = state.read().await.next_session();
    log::info!("session {session_id}: connected");

    // The client opens a unidirectional control stream and sends SETUP first.
    let client_control = connection.accept_uni().await?;
    let mut control_reader = MessageReader::new(client_control);
    let (kind, _) = control_reader.next().await?;
    if kind != control::SETUP {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("expected SETUP, got {kind:#x}").into());
    }

    // The server replies with SETUP on its own control stream.
    let mut server_control = connection.open_uni().await?;
    server_control
        .write_all(&control::encode_server_setup())
        .await?;
    let control_send = Arc::new(Mutex::new(server_control));
    state.write().await.add_session(
        session_id,
        SessionHandle {
            control_send: control_send.clone(),
        },
    );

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

    // Publisher aliases are per session, so data streams and datagrams can be
    // mapped back to their full track name.
    let aliases: Arc<Mutex<HashMap<u64, TrackName>>> = Arc::new(Mutex::new(HashMap::new()));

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
                        handle_request(send, recv, session_id, connection, state, aliases).await
                    {
                        log::warn!("session {session_id}: request ended: {error}");
                    }
                });
            }
            Err(error) => {
                log::info!("session {session_id}: closed: {error}");
                break;
            }
        }
    }

    state.write().await.remove_session(session_id);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestAction {
    PublishNamespace,
    Publish,
    Subscribe,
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
        control::TRACK_STATUS => RequestAction::TrackStatus,
        control::FETCH => RequestAction::Fetch,
        kind if control::is_request_first(kind) => RequestAction::RejectNotSupported,
        _ => RequestAction::CloseSession,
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
    let mut reader = MessageReader::new(recv);
    let (kind, payload) = reader.next().await?;

    match classify_request(kind) {
        RequestAction::PublishNamespace => {
            let request = control::parse_publish_namespace(&payload)?;
            log::info!(
                "session {session_id}: PUBLISH_NAMESPACE {} (request {})",
                TrackName::new(request.namespace.clone(), b"*".to_vec()).label(),
                request.request_id
            );
            send.write_all(&control::encode_request_ok()).await?;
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
            });
        }
        RequestAction::Publish => {
            let request = control::parse_publish(&payload)?;
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            log::info!(
                "session {session_id}: PUBLISH {} alias {}",
                track.label(),
                request.track_alias
            );
            state
                .write()
                .await
                .add_publisher(track.clone(), Publisher { session_id });
            aliases
                .lock()
                .await
                .insert(request.track_alias, track.clone());
            send.write_all(&control::encode_request_ok()).await?;

            let publish_state = state.clone();
            let publish_track = track.clone();
            tokio::spawn(async move {
                let mut send = send;
                loop {
                    match reader.next().await {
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
                            finish_track(
                                &publish_state,
                                &publish_track,
                                session_id,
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
                            finish_track(
                                &publish_state,
                                &publish_track,
                                session_id,
                                control::publish_done_status::TRACK_ENDED,
                                b"publisher disconnected",
                            )
                            .await;
                            break;
                        }
                    }
                }
                let _ = send.finish();
            });
        }
        RequestAction::Subscribe => {
            let request = control::parse_track_status(&payload)?;
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let track_alias = state.read().await.next_alias();
            let control = Arc::new(Mutex::new(send));
            let subscription = Subscription {
                session_id,
                request_id: request.request_id,
                track_alias,
                connection: connection.clone(),
                control: control.clone(),
                forward: true,
            };
            let largest = {
                let mut state = state.write().await;
                state.add_subscription(&track, subscription)
            };
            let largest = match largest {
                Ok(largest) => largest,
                Err(error) => {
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
                    return Ok(());
                }
            };
            log::info!(
                "session {session_id}: SUBSCRIBE {} alias {}",
                track.label(),
                track_alias
            );
            control
                .lock()
                .await
                .write_all(&control::encode_subscribe_ok_with_largest(
                    track_alias,
                    largest,
                ))
                .await?;

            let close_connection = connection.clone();
            let subscribe_state = state.clone();
            let subscribe_track = track.clone();
            let key = (session_id, request.request_id);
            tokio::spawn(async move {
                loop {
                    match reader.next().await {
                        Ok((control::REQUEST_UPDATE, payload)) => {
                            if let Ok(update) = control::parse_request_update(&payload) {
                                for entry in update.parameters {
                                    if entry.kind == params::FORWARD
                                        && let params::Value::Uint8(value) = entry.value
                                    {
                                        subscribe_state.write().await.set_forward(
                                            &subscribe_track,
                                            key,
                                            value != 0,
                                        );
                                    }
                                }
                            }
                            if let Err(error) = control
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
                subscribe_state
                    .write()
                    .await
                    .remove_subscription(&subscribe_track, key);
                let _ = control.lock().await.finish();
            });
        }
        RequestAction::TrackStatus => {
            let request = control::parse_track_status(&payload)?;
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let status = state.read().await.track_status(&track);
            log::info!(
                "session {session_id}: TRACK_STATUS {} -> {:?}",
                track.label(),
                status
            );
            match status {
                Some(largest) => {
                    send.write_all(&control::encode_request_ok_largest(largest))
                        .await?;
                }
                None => {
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
            let track = TrackName::new(request.namespace.clone(), request.track.clone());
            let filter = request
                .parameters
                .iter()
                .find_map(control::location_filter_from_entry);
            let result = state.read().await.fetch(&track, filter.as_ref());
            let Some(result) = result else {
                send.write_all(&control::encode_request_error(
                    control::request_error_code::DOES_NOT_EXIST,
                    0,
                    b"track not found",
                ))
                .await?;
                return Ok(());
            };
            let end = result
                .objects
                .last()
                .map(|object| (object.group, object.object))
                .or(result.largest)
                .unwrap_or((0, 0));
            log::info!(
                "session {session_id}: FETCH {} -> {} objects, end {}:{}",
                track.label(),
                result.objects.len(),
                end.0,
                end.1
            );
            let fetch_ok = control::encode_fetch_ok(result.end_of_track, end.0, end.1, &[], &[])?;
            send.write_all(&fetch_ok).await?;

            let mut bytes = fetch::encode_fetch_header(request.request_id);
            let mut previous = None;
            for object in result.objects {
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

/// Marks a track ended and tells every subscriber with PUBLISH_DONE.
async fn finish_track(
    state: &Shared,
    track: &TrackName,
    session_id: SessionId,
    status: u64,
    reason: &[u8],
) {
    let subscriptions = state.write().await.end_track(track, session_id);
    let message = control::encode_publish_done(status, u64::MAX, reason);
    for subscription in subscriptions {
        let mut send = subscription.control.lock().await;
        if let Err(error) = send.write_all(&message).await {
            log::warn!("could not forward PUBLISH_DONE: {error}");
        }
        let _ = send.finish();
    }
}

async fn forward_data_stream(
    mut stream: RecvStream,
    aliases: Arc<Mutex<HashMap<u64, TrackName>>>,
    state: Shared,
    connection: Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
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
            });
        }
        previous = Some(object.object_id);
        offset += used;
    }
    if !cached.is_empty() {
        let mut state = state.write().await;
        for object in cached {
            state.cache_object(&track, object);
        }
    }

    let subscriptions = state.read().await.subscriptions_for(&track);
    if subscriptions.is_empty() {
        return Ok(());
    }

    let object_bytes = &buffer[header_len..];
    for subscription in subscriptions {
        if !subscription.forward {
            continue;
        }
        let new_header = data::encode_subgroup_header_for(&header, subscription.track_alias);
        let mut out = Vec::with_capacity(new_header.len() + object_bytes.len());
        out.extend_from_slice(&new_header);
        out.extend_from_slice(object_bytes);
        match subscription.connection.open_uni().await {
            Ok(mut send) => {
                if let Err(error) = send.write_all(&out).await {
                    log::warn!("could not forward subgroup: {error}");
                }
                let _ = send.finish();
            }
            Err(error) => log::warn!("could not open forwarding stream: {error}"),
        }
    }
    Ok(())
}

async fn forward_datagram(
    data: &[u8],
    aliases: &Arc<Mutex<HashMap<u64, TrackName>>>,
    state: &Shared,
    connection: &Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if data::is_padding_datagram(data) {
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
        };
        state.write().await.cache_object(&track, object);
    }
    let subscriptions = state.read().await.subscriptions_for(&track);
    if subscriptions.is_empty() {
        return Ok(());
    }

    let rest = &data[a + b..];
    for subscription in subscriptions {
        if !subscription.forward {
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
            RequestAction::RejectNotSupported
        );
        assert_eq!(
            classify_request(control::SUBSCRIBE_OK),
            RequestAction::CloseSession
        );
        assert_eq!(classify_request(0x99), RequestAction::CloseSession);
    }
}
