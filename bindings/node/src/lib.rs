//! Minimal Node.js binding over `moqumoqu-client` (napi-rs spike).

use std::{net::SocketAddr, sync::Arc, time::Duration};

use moqumoqu_client::{
    ClientProfile,
    connect::ConnectOptions,
    session::{ReceivedObject, Session, Subscription as MoqSubscription, TrackPublisher},
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use tokio::sync::Mutex;

#[napi]
pub struct Relay {
    session: Arc<Session>,
}

#[napi]
pub struct Publisher {
    inner: Arc<TrackPublisher>,
    _session: Arc<Session>,
}

#[napi]
pub struct Subscription {
    inner: Mutex<MoqSubscription>,
    _session: Arc<Session>,
}

#[napi(object)]
pub struct ObjectMetadata {
    pub group_id: String,
    pub object_id: String,
    pub payload: Buffer,
}

async fn connect_session(
    relay: String,
    cert_path: String,
    auth_token: Option<String>,
) -> Result<Session> {
    let relay: SocketAddr = relay
        .parse()
        .map_err(|_| Error::new(Status::InvalidArg, "relay must be host:port"))?;
    let cert_der = std::fs::read(&cert_path).map_err(|error| {
        Error::new(Status::GenericFailure, format!("cert read failed: {error}"))
    })?;
    let token = auth_token.unwrap_or_default();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let profile = if token.is_empty() {
        ClientProfile::local_pinned(&cert_der)
    } else {
        ClientProfile::managed(&cert_der, token.as_bytes())
    };
    Session::connect(ConnectOptions {
        server_addr: relay,
        server_name: "localhost",
        profile,
        provider,
        transport: noq::TransportConfig::default(),
        handshake_timeout: Duration::from_secs(10),
    })
    .await
    .map_err(|error| Error::new(Status::GenericFailure, format!("connect failed: {error}")))
}

#[napi]
pub async fn connect(
    relay: String,
    cert_path: String,
    auth_token: Option<String>,
) -> Result<Relay> {
    let session = connect_session(relay, cert_path, auth_token).await?;
    Ok(Relay {
        session: Arc::new(session),
    })
}

#[napi]
impl Relay {
    #[napi]
    pub async fn publish_track(&self, namespace: String, track: String) -> Result<Publisher> {
        let publisher = self
            .session
            .publish_track(&[namespace.as_bytes()], track.as_bytes())
            .await
            .map_err(|error| {
                Error::new(
                    Status::GenericFailure,
                    format!("publish_track failed: {error}"),
                )
            })?;
        Ok(Publisher {
            inner: Arc::new(publisher),
            _session: self.session.clone(),
        })
    }

    #[napi]
    pub async fn subscribe(&self, namespace: String, track: String) -> Result<Subscription> {
        let subscription = self
            .session
            .subscribe(&[namespace.as_bytes()], track.as_bytes())
            .await
            .map_err(|error| {
                Error::new(Status::GenericFailure, format!("subscribe failed: {error}"))
            })?;
        Ok(Subscription {
            inner: Mutex::new(subscription),
            _session: self.session.clone(),
        })
    }

    #[napi]
    pub async fn fetch_group(
        &self,
        namespace: String,
        track: String,
        group_id: String,
    ) -> Result<Vec<ObjectMetadata>> {
        let group_id: u64 = group_id
            .parse()
            .map_err(|_| Error::new(Status::InvalidArg, "group_id must be an unsigned integer"))?;
        let objects = self
            .session
            .fetch_group(&[namespace.as_bytes()], track.as_bytes(), group_id)
            .await
            .map_err(|error| {
                Error::new(Status::GenericFailure, format!("fetch failed: {error}"))
            })?;
        Ok(objects
            .into_iter()
            .map(|object| ObjectMetadata {
                group_id: object.group_id.to_string(),
                object_id: object.object_id.to_string(),
                payload: object.payload.into(),
            })
            .collect())
    }
}

#[napi]
impl Publisher {
    #[napi]
    pub async fn publish(&self, data: Buffer) -> Result<String> {
        let group = self
            .inner
            .publish_object(data.as_ref())
            .await
            .map_err(|error| {
                Error::new(Status::GenericFailure, format!("publish failed: {error}"))
            })?;
        Ok(group.to_string())
    }

    #[napi]
    pub async fn publish_group(&self, data: Vec<Buffer>) -> Result<String> {
        let payloads: Vec<&[u8]> = data.iter().map(|payload| payload.as_ref()).collect();
        let group = self
            .inner
            .publish_group(&payloads)
            .await
            .map_err(|error| {
                Error::new(
                    Status::GenericFailure,
                    format!("publish group failed: {error}"),
                )
            })?;
        Ok(group.to_string())
    }
}

impl Subscription {
    async fn next_received(&self, timeout_ms: Option<u32>) -> Result<Option<ReceivedObject>> {
        let mut guard = self.inner.lock().await;
        let timeout = Duration::from_millis(timeout_ms.unwrap_or(5000) as u64);
        match tokio::time::timeout(timeout, guard.next_object()).await {
            Ok(Ok(object)) => Ok(Some(object)),
            Ok(Err(error)) => Err(Error::new(
                Status::GenericFailure,
                format!("subscription ended: {error}"),
            )),
            Err(_) => Ok(None),
        }
    }
}

#[napi]
impl Subscription {
    #[napi]
    pub async fn next(&self, timeout_ms: Option<u32>) -> Result<Option<Buffer>> {
        Ok(self
            .next_received(timeout_ms)
            .await?
            .map(|object| object.payload.into()))
    }

    #[napi]
    pub async fn next_object(&self, timeout_ms: Option<u32>) -> Result<Option<ObjectMetadata>> {
        Ok(self
            .next_received(timeout_ms)
            .await?
            .map(|object| ObjectMetadata {
                group_id: object.group_id.to_string(),
                object_id: object.object_id.to_string(),
                payload: object.payload.into(),
            }))
    }

    #[napi]
    pub async fn set_forward(&self, forward: bool) -> Result<()> {
        let mut guard = self.inner.lock().await;
        guard.set_forward(forward).await.map_err(|error| {
            Error::new(
                Status::GenericFailure,
                format!("request update failed: {error}"),
            )
        })
    }
}
