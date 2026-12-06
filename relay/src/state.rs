//! Shared relay state: tracks, publishers, subscriptions and sessions.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use noq::{Connection, SendStream};
use tokio::sync::{Mutex, RwLock};

use crate::cache::{CachedObject, ObjectCache};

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
    pub control: Arc<Mutex<SendStream>>,
    pub forward: bool,
}

pub struct Track {
    pub publisher: Option<Publisher>,
    pub subscriptions: HashMap<(SessionId, u64), Subscription>,
    pub largest: Option<(u64, u64)>,
    pub cache: ObjectCache,
    pub end_of_track: bool,
}

impl Track {
    fn new() -> Self {
        Self {
            publisher: None,
            subscriptions: HashMap::new(),
            largest: None,
            cache: ObjectCache::new(600, 4 * 1024 * 1024),
            end_of_track: false,
        }
    }
}

pub struct FetchResult {
    pub objects: Vec<CachedObject>,
    pub largest: Option<(u64, u64)>,
    pub end_of_track: bool,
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
        entry.end_of_track = false;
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

    /// Returns `None` when the track is unknown, otherwise the largest
    /// Location (which may be unknown).
    pub fn track_status(&self, track: &TrackName) -> Option<Option<(u64, u64)>> {
        self.tracks.get(track).map(|entry| entry.largest)
    }

    pub fn fetch(
        &self,
        track: &TrackName,
        filter: Option<&moqumoqu::control::LocationFilter>,
    ) -> Option<FetchResult> {
        let entry = self.tracks.get(track)?;
        Some(FetchResult {
            objects: entry.cache.select(filter, entry.largest),
            largest: entry.largest,
            end_of_track: entry.end_of_track,
        })
    }

    pub fn cache_object(&mut self, track: &TrackName, object: CachedObject) {
        if let Some(entry) = self.tracks.get_mut(track) {
            let location = (object.group, object.object);
            if entry.largest.is_none_or(|current| location > current) {
                entry.largest = Some(location);
            }
            entry.cache.insert(object);
        }
    }

    /// Marks the track ended and returns the subscriptions to notify.
    pub fn end_track(&mut self, track: &TrackName, session_id: SessionId) -> Vec<Subscription> {
        let Some(entry) = self.tracks.get_mut(track) else {
            return Vec::new();
        };
        if !entry
            .publisher
            .as_ref()
            .is_some_and(|publisher| publisher.session_id == session_id)
        {
            return Vec::new();
        }
        entry.publisher = None;
        entry.end_of_track = true;
        entry.subscriptions.values().cloned().collect()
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
    #[test]
    fn cache_updates_status_and_fetch() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(track.clone(), Publisher { session_id: 1 });
        state.cache_object(
            &track,
            CachedObject {
                group: 5,
                object: 0,
                subgroup_id: None,
                priority: 200,
                properties: bytes::Bytes::new(),
                payload: bytes::Bytes::from_static(b"frame"),
                datagram: true,
            },
        );
        assert_eq!(state.track_status(&track), Some(Some((5, 0))));
        let result = state.fetch(&track, None).unwrap();
        assert_eq!(result.objects.len(), 1);
        assert_eq!(result.largest, Some((5, 0)));
        assert!(!result.end_of_track);
    }

    #[test]
    fn end_track_sets_the_fetch_end_flag() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(track.clone(), Publisher { session_id: 1 });
        assert!(state.end_track(&track, 1).is_empty());
        let result = state.fetch(&track, None).unwrap();
        assert!(result.end_of_track);
    }
}
