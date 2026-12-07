//! Client side of relay federation: subscribe to an upstream relay.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use moqumoqu::{control, params};
use tokio::sync::Mutex;

use crate::config::UpstreamConfig;
use crate::session::{
    MessageReader, finish_track, forward_data_stream, forward_datagram, timeout_parameter,
};
use crate::state::{Publisher, SessionHandle, Shared, TrackName};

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
) -> Result<(noq::Endpoint, noq::Connection), Box<dyn Error + Send + Sync>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(config.cert.clone())?;
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let client_config = noq::ClientConfig::new(Arc::new(quic));

    let endpoint = noq::Endpoint::client("0.0.0.0:0".parse()?)?;
    endpoint.set_default_client_config(client_config);
    let connection = endpoint.connect(config.addr, &config.authority)?.await?;
    Ok((endpoint, connection))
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

    let server_control = connection.accept_uni().await?;
    let mut server_control_reader = MessageReader::new(server_control);
    let (kind, payload) = server_control_reader.next().await?;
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

/// Subscribes to `track` on the configured upstream relay and starts forwarding
/// its objects to local subscriptions.
pub async fn ensure_track(
    state: Shared,
    config: Arc<UpstreamConfig>,
    track: TrackName,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if state.read().await.has_upstream_track(&track) {
        return Ok(());
    }

    let (endpoint, connection) = connect_upstream(&config).await?;
    let control_send = setup_upstream(&connection, &config).await?;

    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let (mut request_send, request_recv) = connection.open_bi().await?;
    request_send
        .write_all(&control::encode_subscribe(0, &fields, &track.track))
        .await?;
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
            },
        );
        state.add_upstream_track(track.clone(), session_id);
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
                log::warn!("upstream datagram: {error}");
            }
        }
    });

    let request_state = state.clone();
    let request_track = track.clone();
    let request_connection = connection.clone();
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
                    finish_track(
                        &request_state,
                        &request_track,
                        session_id,
                        0,
                        control::publish_done_status::TRACK_ENDED,
                        b"upstream disconnected",
                    )
                    .await;
                    break;
                }
            }
        }
        request_state.write().await.remove_session(session_id);
        request_connection.close(0u32.into(), b"upstream done");
    });

    Ok(())
}

async fn write_fetch_error(send: &mut noq::SendStream, code: u64, reason: &[u8]) {
    let message = control::encode_request_error(code, 0, reason);
    let _ = send.write_all(&message).await;
    let _ = send.finish();
}

/// Forwards a FETCH for a track that is not in the local cache to the upstream
/// relay, then copies the upstream fetch stream to the downstream subscriber.
pub async fn fetch_track(
    config: Arc<UpstreamConfig>,
    track: &TrackName,
    parameters: &[params::Entry],
    send: &mut noq::SendStream,
    downstream: &noq::Connection,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (endpoint, connection) = match connect_upstream(&config).await {
        Ok(pair) => pair,
        Err(error) => {
            log::warn!("upstream FETCH connect failed: {error}");
            write_fetch_error(
                send,
                control::request_error_code::DOES_NOT_EXIST,
                b"upstream unavailable",
            )
            .await;
            return Ok(());
        }
    };
    let _endpoint = endpoint;
    if let Err(error) = setup_upstream(&connection, &config).await {
        log::warn!("upstream FETCH setup failed: {error}");
        write_fetch_error(
            send,
            control::request_error_code::DOES_NOT_EXIST,
            b"upstream unavailable",
        )
        .await;
        connection.close(0u32.into(), b"fetch failed");
        return Ok(());
    }

    let fields: Vec<&[u8]> = track
        .namespace
        .iter()
        .map(|field| field.as_slice())
        .collect();
    let fetch = match control::encode_fetch_with_parameters(0, &fields, &track.track, parameters) {
        Ok(fetch) => fetch,
        Err(_) => {
            write_fetch_error(
                send,
                control::request_error_code::INVALID_FILTER,
                b"invalid fetch parameters",
            )
            .await;
            connection.close(0u32.into(), b"fetch failed");
            return Ok(());
        }
    };
    let (mut request_send, request_recv) = match connection.open_bi().await {
        Ok(streams) => streams,
        Err(error) => {
            log::warn!("upstream FETCH request failed: {error}");
            write_fetch_error(
                send,
                control::request_error_code::DOES_NOT_EXIST,
                b"upstream unavailable",
            )
            .await;
            connection.close(0u32.into(), b"fetch failed");
            return Ok(());
        }
    };
    request_send.write_all(&fetch).await?;
    let mut request_reader = MessageReader::new(request_recv);
    let (kind, payload) = request_reader.next().await?;

    if kind == control::REQUEST_ERROR {
        let error = control::parse_request_error(&payload).ok();
        let (code, reason) = error
            .map(|error| (error.code, error.reason.into_bytes()))
            .unwrap_or((control::request_error_code::DOES_NOT_EXIST, Vec::new()));
        write_fetch_error(send, code, &reason).await;
        let _ = request_send.finish();
        connection.close(0u32.into(), b"fetch rejected");
        return Ok(());
    }
    if kind != control::FETCH_OK {
        write_fetch_error(
            send,
            control::request_error_code::DOES_NOT_EXIST,
            b"invalid upstream response",
        )
        .await;
        connection.close(3u32.into(), b"PROTOCOL_VIOLATION");
        return Ok(());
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
    Ok(())
}

/// Forwards TRACK_STATUS for a track that is unknown locally to the upstream
/// relay.
pub async fn track_status(
    config: Arc<UpstreamConfig>,
    track: &TrackName,
    send: &mut noq::SendStream,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (endpoint, connection) = match connect_upstream(&config).await {
        Ok(pair) => pair,
        Err(error) => {
            log::warn!("upstream TRACK_STATUS connect failed: {error}");
            send.write_all(&control::encode_request_error(
                control::request_error_code::DOES_NOT_EXIST,
                0,
                b"upstream unavailable",
            ))
            .await?;
            return Ok(());
        }
    };
    let _endpoint = endpoint;
    if let Err(error) = setup_upstream(&connection, &config).await {
        log::warn!("upstream TRACK_STATUS setup failed: {error}");
        send.write_all(&control::encode_request_error(
            control::request_error_code::DOES_NOT_EXIST,
            0,
            b"upstream unavailable",
        ))
        .await?;
        connection.close(0u32.into(), b"track status failed");
        return Ok(());
    }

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
    let (kind, payload) = request_reader.next().await?;
    send.write_all(&control::encode_message(kind, &payload))
        .await?;
    let _ = request_send.finish();
    connection.close(0u32.into(), b"track status done");
    Ok(())
}

/// Mirrors a downstream SUBSCRIBE_NAMESPACE to the upstream relay and forwards
/// NAMESPACE / NAMESPACE_DONE messages to the same downstream control stream.
pub fn forward_namespace(
    config: Arc<UpstreamConfig>,
    prefix: Vec<Vec<u8>>,
    control: Arc<Mutex<noq::SendStream>>,
) {
    tokio::spawn(async move {
        let (endpoint, connection) = match connect_upstream(&config).await {
            Ok(pair) => pair,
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
