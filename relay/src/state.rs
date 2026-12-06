//! Shared relay state: tracks, publishers, subscriptions and sessions.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use noq::Connection;
use tokio::sync::{Mutex, RwLock};

pub type SessionId = u64;
pub type Shared = Arc<RwLock<RelayState>>;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct TrackName {
    pub namespace: Vec<Vec<u8>>,
    pub track: Vec<u8>,
}

impl TrackName {
    pub fn new(namespace: Vec<Vec<u8>>, track: Vec<u8>) -> Self {
        Self { namespace, track }
    }

    pub fn label(&self) -> String {
        let mut fields: Vec<String> = self
            .namespace
            .iter()
            .map(|field| String::from_utf8_lossy(field).into_owned())
            .collect();
        fields.push(String::from_utf8_lossy(&self.track).into_owned());
        fields.join("/")
    }
}

#[derive(Clone)]
pub struct Publisher {
    pub session_id: SessionId,
}

#[derive(Clone)]
pub struct Subscription {
    pub session_id: SessionId,
    pub request_id: u64,
    pub track_alias: u64,
    pub connection: Connection,
    pub forward: bool,
}

pub struct Track {
    pub publisher: Option<Publisher>,
    pub subscriptions: HashMap<(SessionId, u64), Subscription>,
    pub largest: Option<(u64, u64)>,
}

impl Track {
    fn new() -> Self {
        Self {
            publisher: None,
            subscriptions: HashMap::new(),
            largest: None,
        }
    }
}

#[derive(Clone)]
pub struct SessionHandle {
    pub control_send: Arc<Mutex<noq::SendStream>>,
}

pub struct RelayState {
    next_session: AtomicU64,
    next_alias: AtomicU64,
    pub tracks: HashMap<TrackName, Track>,
    pub sessions: HashMap<SessionId, SessionHandle>,
}

impl RelayState {
    pub fn new() -> Self {
        Self {
            next_session: AtomicU64::new(1),
            next_alias: AtomicU64::new(10),
            tracks: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    pub fn next_session(&self) -> SessionId {
        self.next_session.fetch_add(1, Ordering::Relaxed)
    }

    pub fn next_alias(&self) -> u64 {
        self.next_alias.fetch_add(1, Ordering::Relaxed)
    }

    pub fn add_session(&mut self, id: SessionId, handle: SessionHandle) {
        self.sessions.insert(id, handle);
    }

    pub fn remove_session(&mut self, id: SessionId) {
        self.sessions.remove(&id);
        self.cleanup_session(id);
    }

    pub fn add_publisher(&mut self, track: TrackName, publisher: Publisher) {
        let entry = self.tracks.entry(track).or_insert_with(Track::new);
        entry.publisher = Some(publisher);
    }

    pub fn remove_publisher(&mut self, track: &TrackName, session_id: SessionId) {
        if let Some(entry) = self.tracks.get_mut(track)
            && entry
                .publisher
                .as_ref()
                .is_some_and(|publisher| publisher.session_id == session_id)
        {
            entry.publisher = None;
        }
    }

    pub fn add_subscription(
        &mut self,
        track: &TrackName,
        subscription: Subscription,
    ) -> Result<Option<(u64, u64)>, &'static str> {
        let entry = self.tracks.get_mut(track).ok_or("track not found")?;
        if entry.publisher.is_none() {
            return Err("no publisher");
        }
        let largest = entry.largest;
        entry.subscriptions.insert(
            (subscription.session_id, subscription.request_id),
            subscription,
        );
        Ok(largest)
    }

    pub fn remove_subscription(&mut self, track: &TrackName, key: (SessionId, u64)) {
        if let Some(entry) = self.tracks.get_mut(track) {
            entry.subscriptions.remove(&key);
        }
    }

    pub fn set_forward(&mut self, track: &TrackName, key: (SessionId, u64), forward: bool) {
        if let Some(entry) = self.tracks.get_mut(track)
            && let Some(subscription) = entry.subscriptions.get_mut(&key)
        {
            subscription.forward = forward;
        }
    }

    pub fn subscriptions_for(&self, track: &TrackName) -> Vec<Subscription> {
        self.tracks
            .get(track)
            .map(|entry| entry.subscriptions.values().cloned().collect())
            .unwrap_or_default()
    }

    fn cleanup_session(&mut self, session_id: SessionId) {
        let affected: Vec<TrackName> = self
            .tracks
            .iter()
            .filter(|(_, track)| {
                track
                    .publisher
                    .as_ref()
                    .is_some_and(|publisher| publisher.session_id == session_id)
                    || track
                        .subscriptions
                        .values()
                        .any(|subscription| subscription.session_id == session_id)
            })
            .map(|(name, _)| name.clone())
            .collect();

        for name in affected {
            let remove = {
                let Some(track) = self.tracks.get_mut(&name) else {
                    continue;
                };
                if track
                    .publisher
                    .as_ref()
                    .is_some_and(|publisher| publisher.session_id == session_id)
                {
                    track.publisher = None;
                }
                track
                    .subscriptions
                    .retain(|_, subscription| subscription.session_id != session_id);
                track.publisher.is_none() && track.subscriptions.is_empty()
            };
            if remove {
                self.tracks.remove(&name);
            }
        }
    }
}

/// Sends GOAWAY on every session's control stream. Called once during shutdown.
pub async fn send_goaway_all(state: &Shared) {
    let handles: Vec<SessionHandle> = {
        let state = state.read().await;
        state.sessions.values().cloned().collect()
    };
    let message = moqumoqu::control::encode_goaway(None, 10_000);
    for handle in handles {
        let mut send = handle.control_send.lock().await;
        if let Err(error) = send.write_all(&message).await {
            log::warn!("could not send GOAWAY: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_label_uses_namespace_and_name() {
        let track = TrackName::new(
            vec![b"moqumoqu".to_vec(), b"room".to_vec()],
            b"video".to_vec(),
        );
        assert_eq!(track.label(), "moqumoqu/room/video");
    }

    #[test]
    fn aliases_increment() {
        let state = RelayState::new();
        assert_eq!(state.next_alias(), 10);
        assert_eq!(state.next_alias(), 11);
    }

    #[test]
    fn cleanup_removes_publishers_for_the_session() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(track.clone(), Publisher { session_id: 1 });
        assert!(state.tracks.contains_key(&track));
        state.cleanup_session(1);
        assert!(!state.tracks.contains_key(&track));
    }
}
