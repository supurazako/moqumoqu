//! Client side of relay federation: subscribe to an upstream relay.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use bytes::Bytes;
use moqumoqu::{control, fetch, params};
use tokio::sync::Mutex;

use crate::cache::CachedObject;
use crate::config::UpstreamConfig;
use crate::session::{
    MessageReader, announce_track, finish_track, forward_data_stream, forward_datagram,
    send_publish_done_to, timeout_parameter,
};
use crate::state::{
    Publisher, SessionHandle, SessionId, Shared, TrackName, UpstreamNamespace, UpstreamPublish,
    UpstreamSubscription,
};

/// Subscribes to a track on a publisher that has announced the namespace but
/// has not sent PUBLISH for the track yet.
pub async fn ensure_namespace_track(
    state: Shared,
    track: TrackName,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if state.read().await.has_upstream_track(&track) {
        return Ok(());
    }
    let publishers = {
        let state = state.read().await;
        state.namespace_publishers_for(&track)
    };

    for (publisher_session, _publish_request, connection) in publishers {
        let fields: Vec<&[u8]> = track
            .namespace
            .iter()
            .map(|field| field.as_slice())
            .collect();
        let request_id = state
            .read()
            .await
            .next_server_request(publisher_session)
            .ok_or("publisher session disappeared")?;
        let (mut request_send, request_recv) = connection.open_bi().await?;
        request_send
            .write_all(&control::encode_subscribe(
                request_id,
                &fields,
                &track.track,
            ))
            .await?;
        let mut request_reader = MessageReader::new(request_recv);
        let (kind, payload) =
            match tokio::time::timeout(std::time::Duration::from_secs(2), request_reader.next())
                .await
            {
                Ok(Ok(message)) => message,
                Ok(Err(error)) => {
                    log::warn!("namespace publisher {} ended: {error}", track.label());
                    continue;
                }
                Err(_) => {
                    log::warn!("namespace publisher {} timed out", track.label());
                    let _ = request_send.finish();
                    continue;
                }
            };
        if kind == control::REQUEST_ERROR {
            log::info!(
                "namespace publisher {} rejected: {:?}",
                track.label(),
                control::parse_request_error(&payload).ok()
            );
            let _ = request_send.finish();
            continue;
        }
        if kind != control::SUBSCRIBE_OK {
            log::warn!("namespace publisher {} sent {kind:#x}", track.label());
            let _ = request_send.finish();
            continue;
        }
        let ok = control::parse_subscribe_ok_full(&payload)?;
        let aliases = state
            .read()
            .await
            .session_aliases(publisher_session)
            .ok_or("publisher session disappeared")?;
        aliases.lock().await.insert(ok.track_alias, track.clone());
        {
            let mut state = state.write().await;
            state.set_track_properties(&track, ok.properties.clone());
            state.set_timeouts(
                &track,
                timeout_parameter(&ok.properties, params::OBJECT_DELIVERY_TIMEOUT),
                timeout_parameter(&ok.properties, params::SUBGROUP_DELIVERY_TIMEOUT),
            );
            state.add_publisher(
                track.clone(),
                Publisher {
                    session_id: publisher_session,
                    request_id,
                    control: None,
                },
            );
            state.add_upstream_track(track.clone(), publisher_session);
        }
        log::info!(
            "namespace publisher: SUBSCRIBE {} alias {}",
            track.label(),
            ok.track_alias
        );

        let request_state = state.clone();
        let request_track = track.clone();
        tokio::spawn(async move {
            let _request_send = request_send;
            loop {
                match request_reader.next().await {
                    Ok((control::PUBLISH_DONE, payload)) => {
                        let done = control::parse_publish_done(&payload).ok();
                        let status = done
                            .as_ref()
                            .map(|done| done.status_code)
                            .unwrap_or(control::publish_done_status::TRACK_ENDED);
                        let reason = done
                            .as_ref()
                            .map(|done| done.reason.as_bytes().to_vec())
                            .unwrap_or_default();
                        finish_track(
                            &request_state,
                            &request_track,
                            publisher_session,
                            request_id,
                            status,
                            &reason,
                        )
                        .await;
                        break;
                    }
                    Ok((control::PUBLISH_STATE_NOTIFY, payload)) => {
                        crate::session::forward_publish_state(
                            &request_state,
                            &request_track,
                            &payload,
                        )
                        .await;
                    }
                    Ok((kind, _)) => {
                        log::warn!("namespace publisher: unexpected message {kind:#x}");
                    }
                    Err(_) => {
                        finish_track(
                            &request_state,
                            &request_track,
                            publisher_session,
                            request_id,
                            control::publish_done_status::TRACK_ENDED,
                            b"publisher disconnected",
                        )
                        .await;
                        break;
                    }
                }
            }
            request_state
                .write()
                .await
                .remove_upstream_track(&request_track, publisher_session);
        });
        return Ok(());
    }

    Err(format!("no namespace publisher accepted {}", track.label()).into())
}

async fn connect_upstream(
    config: &UpstreamConfig,
    zero_rtt: bool,
) -> Result<(noq::Endpoint, noq::Connection, bool), Box<dyn Error + Send + Sync>> {
    let endpoint = noq::Endpoint::client("0.0.0.0:0".parse()?)?;
    endpoint.set_default_client_config(config.client_config.clone());
    let connecting = endpoint.connect(config.addr, &config.authority)?;
    let (connection, early) = if zero_rtt {
        log::info!("upstream {}: attempting 0-RTT", config.addr);
        match connecting.into_0rtt() {
            Ok((connection, accepted)) => {
                let addr = config.addr;
                tokio::spawn(async move {
                    if accepted.await {
                        log::info!("upstream {addr}: 0-RTT accepted");
                    } else {
                        log::warn!("upstream {addr}: 0-RTT rejected");
                    }
                });
                (connection, true)
            }
            Err(connecting) => (
                tokio::time::timeout(std::time::Duration::from_secs(3), connecting)
                    .await
                    .map_err(|_| "upstream connect timed out")??,
                false,
            ),
        }
    } else {
        (
            tokio::time::timeout(std::time::Duration::from_secs(3), connecting)
                .await
                .map_err(|_| "upstream connect timed out")??,
            false,
        )
    };
    Ok((endpoint, connection, early))
}

async fn setup_upstream(
    connection: &noq::Connection,
    config: &UpstreamConfig,
) -> Result<Arc<Mutex<noq::SendStream>>, Box<dyn Error + Send + Sync>> {
    let mut control_send = connection.open_uni().await?;
    control_send
        .write_all(&control::encode_setup_with_options(
            b"/",
            config.authority.as_bytes(),
            32,
            4,
        ))
        .await?;
    let control_send = Arc::new(Mutex::new(control_send));

    let server_control =
        tokio::time::timeout(std::time::Duration::from_secs(3), connection.accept_uni())
            .await
            .map_err(|_| "upstream setup timed out")??;
    let mut server_control_reader = MessageReader::new(server_control);
    let (kind, payload) = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        server_control_reader.next(),
    )
    .await
    .map_err(|_| "upstream setup timed out")??;
    if kind != control::SETUP {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("expected SETUP from upstream, got {kind:#x}").into());
    }
    let options = control::parse_setup_options(&payload)?;
    log::info!(
        "upstream {}: filter_ranges={} request_updates={} auth_cache={}",
        config.addr,
        options.max_filter_ranges,
        options.max_request_updates,
        options.max_auth_token_cache_size
    );

    let control_connection = connection.clone();
    let control_send_task = control_send.clone();
    tokio::spawn(async move {
        let _control_send = control_send_task;
        match server_control_reader.next().await {
            Ok((control::GOAWAY, _)) => {
                log::info!("upstream: GOAWAY");
                control_connection.close(0u32.into(), b"GOAWAY");
            }
            Ok((kind, _)) => {
                log::error!("upstream: unexpected control message {kind:#x}");
                control_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
            }
            Err(_) => {}
        }
    });
    Ok(control_send)
}

fn spawn_object_readers(
    state: Shared,
    connection: noq::Connection,
    aliases: Arc<Mutex<HashMap<u64, TrackName>>>,
    zero_rtt: bool,
) {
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
                    log::warn!("upstream data stream ended: {error}");
                }
            });
        }
    });

    tokio::spawn(async move {
        if zero_rtt {
            // Early datagrams may be replayed; do not forward them until the
            // server has proven the handshake is fresh.
            if let Err(error) = connection.authenticated().await {
                log::warn!("upstream 0-RTT datagrams discarded: {error}");
                return;
            }
        }
        loop {
            let data = match connection.read_datagram().await {
                Ok(data) => data,
                Err(_) => break,
            };
            if let Err(error) = forward_datagram(&data, &aliases, &state, &connection).await {
                log::warn!("upstream datagram: {error}");
            }
        }
    });
}

/// Subscribes to `track` on the configured upstream relays, trying each in
/// order until one accepts it.
pub async fn ensure_track(
    state: Shared,
    configs: Vec<Arc<UpstreamConfig>>,
    track: TrackName,
    parameters: &[params::Entry],
    zero_rtt: bool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if state.read().await.has_upstream_track(&track) {
        return Ok(());
    }
    let mut last_error: Option<Box<dyn Error + Send + Sync>> = None;
    let all_configs = configs.clone();
    for config in configs {
        let addr = config.addr;
        match ensure_track_on(
            state.clone(),
            config,
            all_configs.clone(),
            track.clone(),
            parameters,
            zero_rtt,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(error) => {
                log::info!("upstream {addr} rejected {}: {error}", track.label());
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "no upstream configured".into()))
}

async fn ensure_track_on(
    state: Shared,
    config: Arc<UpstreamConfig>,
    configs: Vec<Arc<UpstreamConfig>>,
    track: TrackName,
    parameters: &[params::Entry],
    zero_rtt: bool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (endpoint, connection, early) = connect_upstream(&config, zero_rtt).await?;
    let control_send = setup_upstream(&connection, &config).await?;

    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let upstream_parameters: Vec<params::Entry> = parameters
        .iter()
        .filter(|entry| entry.kind != params::FILL_PARAMETERS)
        .cloned()
        .collect();
    let subscribe =
        control::encode_subscribe_with_parameters(0, &fields, &track.track, &upstream_parameters)
            .unwrap_or_else(|_| control::encode_subscribe(0, &fields, &track.track));
    let (mut request_send, request_recv) = connection.open_bi().await?;
    request_send.write_all(&subscribe).await?;
    let mut request_reader = MessageReader::new(request_recv);
    log::info!(
        "upstream: waiting for SUBSCRIBE response for {}",
        track.label()
    );
    let (kind, payload) = request_reader.next().await?;
    log::info!("upstream: SUBSCRIBE response {kind:#x}");
    if kind == control::REQUEST_ERROR {
        let error = control::parse_request_error(&payload).ok();
        connection.close(0u32.into(), b"upstream rejected");
        return Err(format!("upstream rejected {}: {:?}", track.label(), error).into());
    }
    if kind != control::SUBSCRIBE_OK {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("expected SUBSCRIBE_OK from upstream, got {kind:#x}").into());
    }
    let ok = control::parse_subscribe_ok_full(&payload)?;

    let session_id = state.read().await.next_session();
    let aliases = Arc::new(Mutex::new(HashMap::from([(ok.track_alias, track.clone())])));
    {
        let mut state = state.write().await;
        state.add_session(
            session_id,
            SessionHandle {
                connection: connection.clone(),
                aliases: aliases.clone(),
                control_send: control_send.clone(),
                next_request: Arc::new(AtomicU64::new(1)),
                token_cache: Arc::new(Mutex::new(moqumoqu::auth::TokenCache::new(0))),
                seen_requests: Arc::new(Mutex::new(HashSet::new())),
                authorized_tokens: Arc::new(Mutex::new(HashSet::new())),
                auth_failures: Arc::new(Mutex::new(crate::policy::AuthFailureWindow::default())),
            },
        );
        state.set_track_properties(&track, ok.properties.clone());
        state.set_timeouts(
            &track,
            timeout_parameter(&ok.properties, params::OBJECT_DELIVERY_TIMEOUT),
            timeout_parameter(&ok.properties, params::SUBGROUP_DELIVERY_TIMEOUT),
        );
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id,
                request_id: 0,
                control: None,
            },
        );
        state.add_upstream_track(track.clone(), session_id);
        state.add_upstream_subscription(
            track.clone(),
            UpstreamSubscription {
                session_id,
                configs,
                parameters: parameters.to_vec(),
            },
        );
    }
    log::info!(
        "upstream {}: SUBSCRIBE {} alias {}",
        config.addr,
        track.label(),
        ok.track_alias
    );

    let endpoint_connection = connection.clone();
    tokio::spawn(async move {
        let _endpoint = endpoint;
        let _ = endpoint_connection.closed().await;
    });

    spawn_object_readers(state.clone(), connection.clone(), aliases.clone(), early);

    let request_state = state.clone();
    let request_track = track.clone();
    let request_connection = connection.clone();
    let reconnect_sender = state.read().await.reconnect_sender();
    tokio::spawn(async move {
        let _request_send = request_send;
        let mut reconnect = false;
        loop {
            match request_reader.next().await {
                Ok((control::PUBLISH_DONE, payload)) => {
                    let done = control::parse_publish_done(&payload).ok();
                    let status = done
                        .as_ref()
                        .map(|done| done.status_code)
                        .unwrap_or(control::publish_done_status::TRACK_ENDED);
                    let reason = done
                        .as_ref()
                        .map(|done| done.reason.as_bytes().to_vec())
                        .unwrap_or_default();
                    request_state
                        .write()
                        .await
                        .remove_upstream_subscription(&request_track);
                    finish_track(
                        &request_state,
                        &request_track,
                        session_id,
                        0,
                        status,
                        &reason,
                    )
                    .await;
                    break;
                }
                Ok((control::PUBLISH_STATE_NOTIFY, payload)) => {
                    crate::session::forward_publish_state(&request_state, &request_track, &payload)
                        .await;
                }
                Ok((kind, _)) => {
                    log::warn!("upstream: unexpected subscription message {kind:#x}");
                }
                Err(_) => {
                    if let Some(sender) = &reconnect_sender
                        && sender.send((request_track.clone(), session_id)).is_ok()
                    {
                        reconnect = true;
                    } else {
                        finish_track(
                            &request_state,
                            &request_track,
                            session_id,
                            0,
                            control::publish_done_status::TRACK_ENDED,
                            b"upstream disconnected",
                        )
                        .await;
                    }
                    break;
                }
            }
        }
        if !reconnect {
            request_state.write().await.remove_session(session_id);
            request_connection.close(0u32.into(), b"upstream done");
        }
    });

    Ok(())
}

pub(crate) async fn reconnect_track(state: Shared, track: TrackName, old_session: SessionId) {
    let (configs, parameters) = {
        let Some(subscription) = state.read().await.upstream_subscription(&track) else {
            state.write().await.remove_session(old_session);
            return;
        };
        if subscription.session_id != old_session {
            return;
        }
        (subscription.configs, subscription.parameters)
    };
    state
        .write()
        .await
        .detach_upstream_track(&track, old_session);
    state.write().await.remove_session(old_session);
    log::info!("upstream reconnect for {}", track.label());

    loop {
        if state.read().await.subscriptions_for(&track).is_empty() {
            state.write().await.remove_upstream_subscription(&track);
            return;
        }
        let early = tokio::time::timeout(
            std::time::Duration::from_secs(6),
            ensure_track(
                state.clone(),
                configs.clone(),
                track.clone(),
                &parameters,
                true,
            ),
        )
        .await;
        let result = match early {
            Ok(Ok(())) => Ok(Ok(())),
            Ok(Err(error)) => {
                log::warn!("upstream 0-RTT reconnect failed: {error}");
                tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    ensure_track(
                        state.clone(),
                        configs.clone(),
                        track.clone(),
                        &parameters,
                        false,
                    ),
                )
                .await
            }
            Err(_) => {
                log::warn!("upstream 0-RTT reconnect timed out");
                tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    ensure_track(
                        state.clone(),
                        configs.clone(),
                        track.clone(),
                        &parameters,
                        false,
                    ),
                )
                .await
            }
        };
        match result {
            Ok(Ok(())) => {
                if state.read().await.subscriptions_for(&track).is_empty() {
                    if let Some((session_id, connection)) =
                        state.write().await.upstream_connection_for_cleanup(&track)
                    {
                        state.write().await.remove_session(session_id);
                        connection.close(0u32.into(), b"no subscribers");
                    }
                } else {
                    log::info!("upstream reconnect complete for {}", track.label());
                }
                return;
            }
            Ok(Err(error)) => {
                log::warn!("upstream 1-RTT reconnect failed: {error}");
            }
            Err(_) => {
                log::warn!("upstream 1-RTT reconnect timed out");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

async fn write_fetch_error(send: &mut noq::SendStream, code: u64, reason: &[u8]) {
    let message = control::encode_request_error(code, 0, reason);
    let _ = send.write_all(&message).await;
    let _ = send.finish();
}

/// Forwards a FETCH for a track that is not in the local cache to the upstream
/// relay, then copies the upstream fetch stream to the downstream subscriber.
enum FetchResponse {
    Forwarded,
    Rejected(u64, Vec<u8>),
}

pub async fn fetch_track(
    configs: Vec<Arc<UpstreamConfig>>,
    track: &TrackName,
    parameters: &[params::Entry],
    send: &mut noq::SendStream,
    downstream: &noq::Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut last_rejection = None;
    for config in configs {
        match fetch_track_on(config, track, parameters, send, downstream).await {
            Ok(FetchResponse::Forwarded) => return Ok(()),
            Ok(FetchResponse::Rejected(kind, payload)) => {
                last_rejection = Some((kind, payload));
            }
            Err(error) => {
                log::warn!("upstream FETCH failed: {error}");
            }
        }
    }
    if let Some((kind, payload)) = last_rejection {
        send.write_all(&control::encode_message(kind, &payload))
            .await?;
    } else {
        write_fetch_error(
            send,
            control::request_error_code::DOES_NOT_EXIST,
            b"upstream unavailable",
        )
        .await;
    }
    Ok(())
}

async fn fetch_track_on(
    config: Arc<UpstreamConfig>,
    track: &TrackName,
    parameters: &[params::Entry],
    send: &mut noq::SendStream,
    downstream: &noq::Connection,
) -> Result<FetchResponse, Box<dyn Error + Send + Sync>> {
    let (endpoint, connection, _) = connect_upstream(&config, false).await?;
    let _endpoint = endpoint;
    setup_upstream(&connection, &config).await?;

    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let fetch = control::encode_fetch_with_parameters(0, &fields, &track.track, parameters)?;
    let (mut request_send, request_recv) = connection.open_bi().await?;
    request_send.write_all(&fetch).await?;
    let mut request_reader = MessageReader::new(request_recv);
    let (kind, payload) = request_reader.next().await?;

    if kind == control::REQUEST_ERROR {
        let _ = request_send.finish();
        connection.close(0u32.into(), b"fetch rejected");
        return Ok(FetchResponse::Rejected(kind, payload));
    }
    if kind != control::FETCH_OK {
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Err(format!("unexpected FETCH response {kind:#x}").into());
    }

    let ok = control::parse_fetch_ok(&payload)?;
    let response = control::encode_fetch_ok(
        ok.end_of_track,
        ok.end_group,
        ok.end_object,
        &ok.parameters,
        &ok.properties,
    )?;
    send.write_all(&response).await?;

    let mut upstream_stream = connection.accept_uni().await?;
    let mut downstream_stream = downstream.open_uni().await?;
    let mut buffer = [0u8; 4096];
    loop {
        match upstream_stream.read(&mut buffer).await? {
            Some(n) if n > 0 => downstream_stream.write_all(&buffer[..n]).await?,
            _ => break,
        }
    }
    downstream_stream.finish()?;
    let _ = request_send.finish();
    connection.close(0u32.into(), b"fetch done");
    Ok(FetchResponse::Forwarded)
}

/// Forwards TRACK_STATUS for a track that is unknown locally to the upstream
/// relay.
pub async fn track_status(
    configs: Vec<Arc<UpstreamConfig>>,
    track: &TrackName,
    send: &mut noq::SendStream,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut last_error = None;
    for config in configs {
        match track_status_on(config, track).await {
            Ok((kind, payload)) => {
                if kind == control::REQUEST_ERROR {
                    last_error = Some((kind, payload));
                    continue;
                }
                send.write_all(&control::encode_message(kind, &payload))
                    .await?;
                return Ok(());
            }
            Err(error) => {
                log::warn!("upstream TRACK_STATUS failed: {error}");
            }
        }
    }
    if let Some((kind, payload)) = last_error {
        send.write_all(&control::encode_message(kind, &payload))
            .await?;
    } else {
        send.write_all(&control::encode_request_error(
            control::request_error_code::DOES_NOT_EXIST,
            0,
            b"upstream unavailable",
        ))
        .await?;
    }
    Ok(())
}

async fn track_status_on(
    config: Arc<UpstreamConfig>,
    track: &TrackName,
) -> Result<(u64, Vec<u8>), Box<dyn Error + Send + Sync>> {
    let (endpoint, connection, _) = connect_upstream(&config, false).await?;
    let _endpoint = endpoint;
    setup_upstream(&connection, &config).await?;
    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let (mut request_send, request_recv) = connection.open_bi().await?;
    request_send
        .write_all(&control::encode_track_status(0, &fields, &track.track))
        .await?;
    let mut request_reader = MessageReader::new(request_recv);
    let response = request_reader.next().await?;
    let _ = request_send.finish();
    connection.close(0u32.into(), b"track status done");
    Ok(response)
}

/// Mirrors a downstream SUBSCRIBE_NAMESPACE to the upstream relay and forwards
/// NAMESPACE / NAMESPACE_DONE messages to the same downstream control stream.
pub fn forward_namespace(
    configs: Vec<Arc<UpstreamConfig>>,
    prefix: Vec<Vec<u8>>,
    control: Arc<Mutex<noq::SendStream>>,
) {
    let Some(config) = configs.into_iter().next() else {
        return;
    };
    tokio::spawn(async move {
        let (endpoint, connection, _) = match connect_upstream(&config, false).await {
            Ok(triple) => triple,
            Err(error) => {
                log::warn!("upstream namespace connect failed: {error}");
                return;
            }
        };
        let _endpoint = endpoint;
        if let Err(error) = setup_upstream(&connection, &config).await {
            log::warn!("upstream namespace setup failed: {error}");
            connection.close(0u32.into(), b"namespace failed");
            return;
        }
        let fields: Vec<&[u8]> = prefix.iter().map(|field| field.as_slice()).collect();
        let (mut request_send, request_recv) = match connection.open_bi().await {
            Ok(streams) => streams,
            Err(error) => {
                log::warn!("upstream namespace request failed: {error}");
                connection.close(0u32.into(), b"namespace failed");
                return;
            }
        };
        if let Err(error) = request_send
            .write_all(&control::encode_subscribe_namespace(0, &fields))
            .await
        {
            log::warn!("upstream namespace write failed: {error}");
            connection.close(0u32.into(), b"namespace failed");
            return;
        }
        let mut request_reader = MessageReader::new(request_recv);
        match request_reader.next().await {
            Ok((control::REQUEST_OK, _)) => {}
            Ok((kind, payload)) => {
                log::info!(
                    "upstream namespace rejected {kind:#x}: {:?}",
                    control::parse_request_error(&payload).ok()
                );
                connection.close(0u32.into(), b"namespace rejected");
                return;
            }
            Err(error) => {
                log::warn!("upstream namespace response failed: {error}");
                connection.close(0u32.into(), b"namespace failed");
                return;
            }
        }

        loop {
            match request_reader.next().await {
                Ok((kind @ (control::NAMESPACE | control::NAMESPACE_DONE), payload)) => {
                    let message = control::encode_message(kind, &payload);
                    if let Err(error) = control.lock().await.write_all(&message).await {
                        log::debug!("downstream namespace ended: {error}");
                        break;
                    }
                }
                Ok((kind, _)) => {
                    log::warn!("upstream namespace: unexpected message {kind:#x}");
                }
                Err(_) => break,
            }
        }
        let _ = request_send.finish();
        connection.close(0u32.into(), b"namespace done");
    });
}

/// Mirrors a downstream SUBSCRIBE_TRACKS request to the upstream relay.
///
/// Upstream PUBLISH messages are registered as local publishers and are then
/// pushed to matching downstream discovery subscribers.
pub fn forward_subscribe_tracks(
    state: Shared,
    configs: Vec<Arc<UpstreamConfig>>,
    prefix: Vec<Vec<u8>>,
    downstream_control: Arc<Mutex<noq::SendStream>>,
) {
    let Some(config) = configs.into_iter().next() else {
        return;
    };
    tokio::spawn(async move {
        let (endpoint, connection, _) = match connect_upstream(&config, false).await {
            Ok(triple) => triple,
            Err(error) => {
                log::warn!("upstream tracks connect failed: {error}");
                return;
            }
        };
        let _endpoint = endpoint;
        let control_send = match setup_upstream(&connection, &config).await {
            Ok(control_send) => control_send,
            Err(error) => {
                log::warn!("upstream tracks setup failed: {error}");
                connection.close(0u32.into(), b"tracks failed");
                return;
            }
        };
        let session_id = state.read().await.next_session();
        let aliases: Arc<Mutex<HashMap<u64, TrackName>>> = Arc::new(Mutex::new(HashMap::new()));
        state.write().await.add_session(
            session_id,
            SessionHandle {
                connection: connection.clone(),
                aliases: aliases.clone(),
                control_send,
                next_request: Arc::new(AtomicU64::new(1)),
                token_cache: Arc::new(Mutex::new(moqumoqu::auth::TokenCache::new(0))),
                seen_requests: Arc::new(Mutex::new(HashSet::new())),
                authorized_tokens: Arc::new(Mutex::new(HashSet::new())),
                auth_failures: Arc::new(Mutex::new(crate::policy::AuthFailureWindow::default())),
            },
        );

        let fields: Vec<&[u8]> = prefix.iter().map(|field| field.as_slice()).collect();
        let (mut request_send, request_recv) = match connection.open_bi().await {
            Ok(streams) => streams,
            Err(error) => {
                log::warn!("upstream tracks request failed: {error}");
                cleanup_tracks_session(&state, session_id, &connection).await;
                return;
            }
        };
        if let Err(error) = request_send
            .write_all(&control::encode_subscribe_tracks(0, &fields))
            .await
        {
            log::warn!("upstream tracks write failed: {error}");
            cleanup_tracks_session(&state, session_id, &connection).await;
            return;
        }
        let mut request_reader = MessageReader::new(request_recv);
        match request_reader.next().await {
            Ok((control::REQUEST_OK, _)) => {}
            Ok((kind, payload)) => {
                log::info!(
                    "upstream tracks rejected {kind:#x}: {:?}",
                    control::parse_request_error(&payload).ok()
                );
                cleanup_tracks_session(&state, session_id, &connection).await;
                return;
            }
            Err(error) => {
                log::warn!("upstream tracks response failed: {error}");
                cleanup_tracks_session(&state, session_id, &connection).await;
                return;
            }
        }
        // Keep the SUBSCRIBE_TRACKS request stream open for the lifetime of
        // this upstream discovery session. PUBLISH_SKIPPED responses are
        // forwarded to the downstream request stream.
        let _request_send = request_send;
        tokio::spawn(async move {
            loop {
                match request_reader.next().await {
                    Ok((control::PUBLISH_SKIPPED, payload)) => {
                        let message = control::encode_message(control::PUBLISH_SKIPPED, &payload);
                        if downstream_control
                            .lock()
                            .await
                            .write_all(&message)
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok((kind, _)) => {
                        log::debug!("upstream tracks: request message {kind:#x}");
                    }
                    Err(_) => break,
                }
            }
        });

        spawn_object_readers(state.clone(), connection.clone(), aliases.clone(), false);

        loop {
            let (mut send, recv) = match connection.accept_bi().await {
                Ok(streams) => streams,
                Err(_) => break,
            };
            let publish_state = state.clone();
            let publish_aliases = aliases.clone();
            let publish_connection = connection.clone();
            tokio::spawn(async move {
                let mut reader = MessageReader::new(recv);
                let (kind, payload) = match reader.next().await {
                    Ok(message) => message,
                    Err(_) => return,
                };
                if kind != control::PUBLISH {
                    if control::is_request(kind) {
                        let _ = send
                            .write_all(&control::encode_request_error(
                                control::request_error_code::NOT_SUPPORTED,
                                0,
                                b"not supported",
                            ))
                            .await;
                    } else {
                        publish_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                    }
                    return;
                }
                let Ok(publish) = control::parse_publish(&payload) else {
                    publish_connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
                    return;
                };
                let track = TrackName::new(publish.namespace.clone(), publish.track.clone());
                if publish_aliases
                    .lock()
                    .await
                    .insert(publish.track_alias, track.clone())
                    .is_some()
                {
                    log::error!("upstream tracks: duplicate alias {}", publish.track_alias);
                    publish_connection.close(5u32.into(), b"DUPLICATE_TRACK_ALIAS");
                    return;
                }
                let first_publisher = {
                    let mut state = publish_state.write().await;
                    state.set_track_properties(&track, publish.properties.clone());
                    state.set_timeouts(
                        &track,
                        timeout_parameter(&publish.properties, params::OBJECT_DELIVERY_TIMEOUT),
                        timeout_parameter(&publish.properties, params::SUBGROUP_DELIVERY_TIMEOUT),
                    );
                    let first = state.add_publisher(
                        track.clone(),
                        Publisher {
                            session_id,
                            request_id: publish.request_id,
                            control: None,
                        },
                    );
                    state.add_upstream_track(track.clone(), session_id);
                    first
                };
                if send.write_all(&control::encode_request_ok()).await.is_err() {
                    return;
                }
                log::info!(
                    "upstream tracks: PUBLISH {} alias {}",
                    track.label(),
                    publish.track_alias
                );
                if first_publisher {
                    announce_track(&publish_state, &track, session_id).await;
                }

                loop {
                    match reader.next().await {
                        Ok((control::PUBLISH_STATE_NOTIFY, payload)) => {
                            crate::session::forward_publish_state(&publish_state, &track, &payload)
                                .await;
                        }
                        Ok((control::PUBLISH_DONE, payload)) => {
                            let done = control::parse_publish_done(&payload).ok();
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
                                &track,
                                session_id,
                                publish.request_id,
                                status,
                                &reason,
                            )
                            .await;
                            break;
                        }
                        Ok((kind, _)) => {
                            log::warn!("upstream tracks: unexpected PUBLISH message {kind:#x}");
                        }
                        Err(_) => {
                            finish_track(
                                &publish_state,
                                &track,
                                session_id,
                                publish.request_id,
                                control::publish_done_status::TRACK_ENDED,
                                b"upstream disconnected",
                            )
                            .await;
                            break;
                        }
                    }
                }
                if !publish_state.read().await.has_publisher(&track) {
                    publish_state
                        .write()
                        .await
                        .remove_upstream_track(&track, session_id);
                }
            });
        }

        cleanup_tracks_session(&state, session_id, &connection).await;
    });
}

async fn cleanup_tracks_session(
    state: &Shared,
    session_id: SessionId,
    connection: &noq::Connection,
) {
    let removed = state.write().await.remove_session(session_id);
    for (_track, subscriptions) in removed.tracks {
        send_publish_done_to(
            subscriptions,
            control::publish_done_status::TRACK_ENDED,
            b"upstream tracks disconnected",
        )
        .await;
    }
    connection.close(0u32.into(), b"upstream tracks done");
}

/// Fetches the fill range from the upstream relay and inserts the objects into
/// the local cache. The downstream fill stream then reads exactly the same
/// cache as a local subscription.
pub async fn fill_cache(
    state: Shared,
    configs: Vec<Arc<UpstreamConfig>>,
    track: &TrackName,
    fill_parameters: &[params::Entry],
    location: Option<control::LocationFilter>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    for config in configs {
        match fill_cache_on(state.clone(), config, track, fill_parameters, location).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => log::warn!("upstream fill failed: {error}"),
        }
    }
    Ok(())
}

async fn fill_cache_on(
    state: Shared,
    config: Arc<UpstreamConfig>,
    track: &TrackName,
    fill_parameters: &[params::Entry],
    location: Option<control::LocationFilter>,
) -> Result<bool, Box<dyn Error + Send + Sync>> {
    let (endpoint, connection, _) = connect_upstream(&config, false).await?;
    let _endpoint = endpoint;
    setup_upstream(&connection, &config).await?;

    let mut fetch_parameters: Vec<params::Entry> = fill_parameters
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                params::LOCATION_FILTER
                    | params::SUBGROUP_FILTER
                    | params::OBJECT_ID_FILTER
                    | params::PRIORITY_FILTER
                    | params::OBJECT_PROPERTY_FILTER
            )
        })
        .cloned()
        .collect();
    if !fetch_parameters
        .iter()
        .any(|entry| entry.kind == params::LOCATION_FILTER)
        && let Some(location) = location
    {
        fetch_parameters.push(control::location_filter_entry(location)?);
    }

    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let fetch_message =
        control::encode_fetch_with_parameters(0, &fields, &track.track, &fetch_parameters)?;
    let (mut request_send, request_recv) = connection.open_bi().await?;
    request_send.write_all(&fetch_message).await?;
    let mut request_reader = MessageReader::new(request_recv);
    let (kind, payload) = request_reader.next().await?;
    if kind != control::FETCH_OK {
        log::info!(
            "upstream fill {} rejected: {:?}",
            track.label(),
            control::parse_request_error(&payload).ok()
        );
        let _ = request_send.finish();
        connection.close(0u32.into(), b"fill rejected");
        return Ok(false);
    }

    let mut upstream_stream = connection.accept_uni().await?;
    let mut buffer = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        match upstream_stream.read(&mut chunk).await? {
            Some(n) if n > 0 => {
                buffer.extend_from_slice(&chunk[..n]);
                if buffer.len() > 8 * 1024 * 1024 {
                    log::warn!("upstream fill stream exceeds 8 MiB");
                    break;
                }
            }
            _ => break,
        }
    }
    if buffer.is_empty() {
        let _ = request_send.finish();
        connection.close(0u32.into(), b"fill done");
        return Ok(true);
    }
    let (_header, header_len) = fetch::parse_fetch_header(&buffer)?;
    let mut offset = header_len;
    let mut previous: Option<fetch::FetchContext> = None;
    let mut objects = Vec::new();
    while offset < buffer.len() {
        let (object, context, used) =
            fetch::parse_fetch_object(&buffer[offset..], previous.as_ref())?;
        offset += used;
        previous = Some(context);
        let fetch::FetchObject::Object {
            group_id,
            subgroup_id,
            object_id,
            publisher_priority,
            properties,
            payload,
            datagram,
        } = object
        else {
            continue;
        };
        objects.push(CachedObject {
            group: group_id,
            object: object_id,
            subgroup_id,
            priority: publisher_priority,
            properties: Bytes::copy_from_slice(properties),
            payload: Bytes::copy_from_slice(payload),
            datagram,
            received_at: Instant::now(),
        });
    }
    let object_count = objects.len();
    if !objects.is_empty() {
        let mut state = state.write().await;
        for object in objects {
            if state.mark_object(track, object.group, object.object) {
                state.cache_object(track, object);
            }
        }
    }
    log::info!(
        "upstream fill {}: fetched {} cached objects",
        track.label(),
        object_count
    );
    let _ = request_send.finish();
    connection.close(0u32.into(), b"fill done");
    Ok(true)
}

/// Forwards a local PUBLISH_NAMESPACE to the first upstream relay that
/// accepts it.
pub async fn publish_namespace(
    state: Shared,
    configs: Vec<Arc<UpstreamConfig>>,
    namespace: Vec<Vec<u8>>,
    local_session: SessionId,
    local_request: u64,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut last_error: Option<Box<dyn Error + Send + Sync>> = None;
    for config in configs.into_iter().filter(|config| config.publish) {
        match publish_namespace_on(
            state.clone(),
            config,
            namespace.clone(),
            local_session,
            local_request,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

async fn publish_namespace_on(
    state: Shared,
    config: Arc<UpstreamConfig>,
    namespace: Vec<Vec<u8>>,
    local_session: SessionId,
    local_request: u64,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (endpoint, connection, _) = connect_upstream(&config, false).await?;
    let _control_send = setup_upstream(&connection, &config).await?;

    let fields: Vec<&[u8]> = namespace.iter().map(|field| field.as_slice()).collect();
    let (mut send, recv) = connection.open_bi().await?;
    send.write_all(&control::encode_publish_namespace(0, &fields))
        .await?;
    let mut reader = MessageReader::new(recv);
    match reader.next().await {
        Ok((control::REQUEST_OK, _)) => {}
        Ok((kind, payload)) => {
            log::info!(
                "upstream publish namespace rejected {kind:#x}: {:?}",
                control::parse_request_error(&payload).ok()
            );
            connection.close(0u32.into(), b"namespace rejected");
            return Err("upstream namespace rejected".into());
        }
        Err(error) => {
            connection.close(0u32.into(), b"namespace failed");
            return Err(error);
        }
    }

    let key = (local_session, local_request);
    state.write().await.add_upstream_namespace(
        key,
        UpstreamNamespace {
            local_session,
            local_request,
            namespace,
            connection: connection.clone(),
            control: Arc::new(Mutex::new(send)),
            next_request: Arc::new(AtomicU64::new(2)),
            next_alias: Arc::new(AtomicU64::new(1)),
        },
    );
    log::info!("upstream publish namespace stored for request {local_request}");

    let ns_state = state.clone();
    let ns_connection = connection.clone();
    tokio::spawn(async move {
        let _endpoint = endpoint;
        let _reader = reader;
        let _ = ns_connection.closed().await;
        ns_state.write().await.remove_upstream_namespace(key);
    });
    Ok(())
}

/// Forwards a local PUBLISH to the upstream namespace session and stores the
/// upstream Track Alias for object forwarding.
pub async fn publish_track(
    state: Shared,
    track: TrackName,
    local_session: SessionId,
    local_request: u64,
    properties: &[params::Entry],
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let namespace = {
        let state = state.read().await;
        state.upstream_namespace_for(local_session, &track.namespace)
    };
    let Some(namespace) = namespace else {
        log::debug!(
            "no upstream namespace for local publisher {}",
            track.label()
        );
        return Ok(());
    };
    let request_id = namespace.next_request.fetch_add(2, Ordering::Relaxed);
    let track_alias = namespace.next_alias.fetch_add(1, Ordering::Relaxed);
    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let message = control::encode_publish_with_properties(
        request_id,
        &fields,
        &track.track,
        track_alias,
        properties,
    )?;
    let (mut send, recv) = namespace.connection.open_bi().await?;
    send.write_all(&message).await?;
    let mut reader = MessageReader::new(recv);
    match reader.next().await {
        Ok((control::REQUEST_OK, _)) => {}
        Ok((kind, payload)) => {
            log::info!(
                "upstream PUBLISH {} rejected {kind:#x}: {:?}",
                track.label(),
                control::parse_request_error(&payload).ok()
            );
            let _ = send.finish();
            return Err("upstream publish rejected".into());
        }
        Err(error) => {
            let _ = send.finish();
            return Err(error);
        }
    }

    let key = (local_session, local_request);
    let control = Arc::new(Mutex::new(send));
    state.write().await.add_upstream_publish(
        key,
        UpstreamPublish {
            namespace_key: (namespace.local_session, namespace.local_request),
            track: track.clone(),
            connection: namespace.connection.clone(),
            control: control.clone(),
            track_alias,
            forward: true,
            priority: 128,
            group_order: 1,
        },
    );
    log::info!("upstream PUBLISH {} alias {}", track.label(), track_alias);

    tokio::spawn(async move {
        loop {
            match reader.next().await {
                Ok((control::REQUEST_UPDATE, payload)) => {
                    apply_upstream_update(&state, key, &payload).await;
                    if let Err(error) = control
                        .lock()
                        .await
                        .write_all(&control::encode_request_ok())
                        .await
                    {
                        log::warn!("upstream publish update failed: {error}");
                        break;
                    }
                }
                Ok((kind, _)) => {
                    log::debug!("upstream publish message {kind:#x}");
                }
                Err(_) => break,
            }
        }
        state.write().await.remove_upstream_publish(key);
    });
    Ok(())
}

async fn apply_upstream_update(state: &Shared, key: (SessionId, u64), payload: &[u8]) {
    let Ok(update) = control::parse_request_update(payload) else {
        return;
    };
    let mut forward = None;
    let mut priority = None;
    let mut group_order = None;
    for entry in update.parameters {
        match (entry.kind, entry.value) {
            (params::FORWARD, params::Value::Uint8(value)) => forward = Some(value != 0),
            (params::SUBSCRIBER_PRIORITY, params::Value::Uint8(value)) => {
                priority = Some(value);
            }
            (params::GROUP_ORDER, params::Value::Uint8(value)) => {
                group_order = Some(value);
            }
            _ => {}
        }
    }
    log::info!(
        "upstream publish {key:?}: forward={forward:?} priority={priority:?} group_order={group_order:?}"
    );
    state
        .write()
        .await
        .update_upstream_publish(key, forward, priority, group_order);
}

pub async fn forward_publish_state_upstream(
    state: &Shared,
    local_session: SessionId,
    local_request: u64,
    payload: &[u8],
) {
    let key = (local_session, local_request);
    let Some(publish) = state.read().await.upstream_publish(key) else {
        return;
    };
    let message = control::encode_message(control::PUBLISH_STATE_NOTIFY, payload);
    if let Err(error) = publish.control.lock().await.write_all(&message).await {
        log::warn!("could not forward PUBLISH_STATE_NOTIFY upstream: {error}");
    }
}

pub async fn close_publish(
    state: &Shared,
    local_session: SessionId,
    local_request: u64,
    status: u64,
    reason: &[u8],
) {
    let key = (local_session, local_request);
    let Some(publish) = state.write().await.remove_upstream_publish(key) else {
        return;
    };
    let message = control::encode_publish_done(status, u64::MAX, reason);
    let mut control = publish.control.lock().await;
    if let Err(error) = control.write_all(&message).await {
        log::warn!("could not send upstream PUBLISH_DONE: {error}");
    }
    let _ = control.finish();
}

pub async fn close_namespace(state: &Shared, local_session: SessionId, local_request: u64) {
    let key = (local_session, local_request);
    let Some(namespace) = state.write().await.remove_upstream_namespace(key) else {
        return;
    };
    let publishes = state
        .write()
        .await
        .take_upstream_publishes_for_namespace(key);
    for publish in publishes {
        let message = control::encode_publish_done(
            control::publish_done_status::TRACK_ENDED,
            u64::MAX,
            b"namespace closed",
        );
        let mut control = publish.control.lock().await;
        let _ = control.write_all(&message).await;
        let _ = control.finish();
    }
    let message = control::encode_namespace_done(&[]);
    let mut control = namespace.control.lock().await;
    let _ = control.write_all(&message).await;
    let _ = control.finish();
    namespace.connection.close(0u32.into(), b"namespace closed");
}
