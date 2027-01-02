//! Shared relay state: tracks, publishers, subscriptions and sessions.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use noq::{Connection, SendStream};
use tokio::sync::{Mutex, RwLock};

use crate::cache::{CachedObject, ObjectCache};
use crate::config::{CacheConfig, UpstreamConfig};
use crate::filters::FilterSet;
use crate::policy::{AuthFailureLog, AuthFailureWindow, AuthPolicy};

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
    pub request_id: u64,
    /// The publisher's request stream, when the relay can send it
    /// REQUEST_UPDATE (a local PUBLISH). Discovery-only publishers have None.
    pub control: Option<Arc<Mutex<SendStream>>>,
}

#[derive(Clone)]
pub struct Subscription {
    pub session_id: SessionId,
    pub request_id: u64,
    pub track_alias: u64,
    pub connection: Connection,
    pub control: Arc<Mutex<SendStream>>,
    pub forward: bool,
    pub filter: FilterSet,
    pub object_timeout: Option<Duration>,
    pub subgroup_timeout: Option<Duration>,
    pub subscriber_priority: u8,
    pub group_order: u8,
}

pub struct Track {
    pub publishers: HashMap<(SessionId, u64), Publisher>,
    pub subscriptions: HashMap<(SessionId, u64), Subscription>,
    pub largest: Option<(u64, u64)>,
    pub cache: ObjectCache,
    pub end_of_track: bool,
    pub object_timeout: Option<Duration>,
    pub subgroup_timeout: Option<Duration>,
    pub properties: Vec<moqumoqu::params::Entry>,
    seen: HashSet<(u64, u64)>,
    seen_order: VecDeque<(u64, u64)>,
}

impl Track {
    fn new(cache_config: CacheConfig) -> Self {
        Self {
            publishers: HashMap::new(),
            subscriptions: HashMap::new(),
            largest: None,
            cache: ObjectCache::new(
                cache_config.max_objects,
                cache_config.max_bytes,
                cache_config.ttl,
            ),
            end_of_track: false,
            object_timeout: None,
            subgroup_timeout: None,
            properties: Vec::new(),
            seen: HashSet::new(),
            seen_order: VecDeque::new(),
        }
    }
}

pub struct FetchResult {
    pub objects: Vec<CachedObject>,
    pub largest: Option<(u64, u64)>,
    pub end_of_track: bool,
}

pub struct RemovedSession {
    pub namespaces: Vec<Vec<Vec<u8>>>,
    pub tracks: Vec<(TrackName, Vec<Subscription>)>,
}

pub type AliasMap = Arc<Mutex<HashMap<u64, TrackName>>>;

#[derive(Clone)]
pub struct SessionHandle {
    pub connection: Connection,
    pub aliases: AliasMap,
    pub control_send: Arc<Mutex<noq::SendStream>>,
    pub next_request: Arc<AtomicU64>,
    pub token_cache: Arc<Mutex<moqumoqu::auth::TokenCache>>,
    pub seen_requests: Arc<Mutex<HashSet<u64>>>,
    /// Token values used by authorized requests in this managed session.
    pub authorized_tokens: Arc<Mutex<HashSet<Vec<u8>>>>,
    pub auth_failures: Arc<Mutex<AuthFailureWindow>>,
}

impl SessionHandle {
    pub fn next_request(&self) -> u64 {
        self.next_request.fetch_add(2, Ordering::Relaxed)
    }
}

#[derive(Clone)]
pub struct NamespaceSubscription {
    pub session_id: SessionId,
    pub request_id: u64,
    pub prefix: Vec<Vec<u8>>,
    pub control: Arc<Mutex<noq::SendStream>>,
}

#[derive(Default)]
pub struct NamespaceEntry {
    pub publishers: HashMap<SessionId, u64>,
}

#[derive(Clone)]
pub struct TrackSubscription {
    pub session_id: SessionId,
    pub request_id: u64,
    pub prefix: Vec<Vec<u8>>,
    pub parameters: Vec<moqumoqu::params::Entry>,
    pub connection: Connection,
}

/// An upstream PUBLISH_NAMESPACE session owned by a local publisher.
#[derive(Clone)]
pub struct UpstreamNamespace {
    pub local_session: SessionId,
    pub local_request: u64,
    pub namespace: Vec<Vec<u8>>,
    pub connection: Connection,
    pub control: Arc<Mutex<SendStream>>,
    pub next_request: Arc<AtomicU64>,
    pub next_alias: Arc<AtomicU64>,
}

/// Reconnect metadata for a pull subscription to an upstream relay.
#[derive(Clone)]
pub struct UpstreamSubscription {
    pub session_id: SessionId,
    pub configs: Vec<Arc<UpstreamConfig>>,
    pub parameters: Vec<moqumoqu::params::Entry>,
}

/// One local PUBLISH forwarded to an upstream relay.
#[derive(Clone)]
pub struct UpstreamPublish {
    pub namespace_key: (SessionId, u64),
    pub track: TrackName,
    pub connection: Connection,
    pub control: Arc<Mutex<SendStream>>,
    pub track_alias: u64,
    pub forward: bool,
    pub priority: u8,
    pub group_order: u8,
}

pub struct RelayState {
    next_session: AtomicU64,
    next_alias: AtomicU64,
    pub tracks: HashMap<TrackName, Track>,
    pub sessions: HashMap<SessionId, SessionHandle>,
    pub namespaces: HashMap<Vec<Vec<u8>>, NamespaceEntry>,
    pub namespace_subscriptions: HashMap<(SessionId, u64), NamespaceSubscription>,
    pub track_subscriptions: HashMap<(SessionId, u64), TrackSubscription>,
    /// SUBSCRIBE requests waiting for a matching PUBLISH.
    pub pending_subscriptions: HashMap<(SessionId, u64), (TrackName, Subscription)>,
    /// Tracks currently subscribed to through an upstream relay.
    pub upstream_tracks: HashMap<TrackName, SessionId>,
    pub upstream_subscriptions: HashMap<TrackName, UpstreamSubscription>,
    pub upstreams: Vec<Arc<UpstreamConfig>>,
    reconnect_sender: Option<tokio::sync::mpsc::UnboundedSender<(TrackName, SessionId)>>,
    pub upstream_namespaces: HashMap<(SessionId, u64), UpstreamNamespace>,
    pub upstream_publishes: HashMap<(SessionId, u64), UpstreamPublish>,
    cache_config: CacheConfig,
    auth_policy: Option<Arc<AuthPolicy>>,
    public_view: Option<Vec<Vec<u8>>>,
    auth_failure_log: Arc<Mutex<AuthFailureLog>>,
    max_sessions: usize,
}

impl RelayState {
    pub fn new() -> Self {
        Self {
            next_session: AtomicU64::new(1),
            next_alias: AtomicU64::new(10),
            tracks: HashMap::new(),
            sessions: HashMap::new(),
            namespaces: HashMap::new(),
            namespace_subscriptions: HashMap::new(),
            track_subscriptions: HashMap::new(),
            pending_subscriptions: HashMap::new(),
            upstream_tracks: HashMap::new(),
            upstream_subscriptions: HashMap::new(),
            upstreams: Vec::new(),
            reconnect_sender: None,
            upstream_namespaces: HashMap::new(),
            upstream_publishes: HashMap::new(),
            cache_config: CacheConfig::default(),
            auth_policy: None,
            public_view: None,
            auth_failure_log: Arc::new(Mutex::new(AuthFailureLog::default())),
            max_sessions: 32,
        }
    }

    pub fn next_session(&self) -> SessionId {
        self.next_session.fetch_add(1, Ordering::Relaxed)
    }

    pub fn set_upstreams(&mut self, upstreams: Vec<Arc<UpstreamConfig>>) {
        self.upstreams = upstreams;
    }

    pub fn set_cache_config(&mut self, cache_config: CacheConfig) {
        self.cache_config = cache_config;
    }

    pub fn set_auth_policy(&mut self, auth_policy: Option<Arc<AuthPolicy>>) {
        self.auth_policy = auth_policy;
    }

    pub fn set_public_view(&mut self, namespace_prefix: Option<Vec<Vec<u8>>>) {
        self.public_view = namespace_prefix;
    }

    pub fn public_view(&self) -> Option<Vec<Vec<u8>>> {
        self.public_view.clone()
    }

    pub fn set_max_sessions(&mut self, max_sessions: usize) {
        self.max_sessions = max_sessions;
    }

    pub fn has_session_capacity(&self) -> bool {
        self.sessions.len() < self.max_sessions
    }

    pub fn auth_policy(&self) -> Option<Arc<AuthPolicy>> {
        self.auth_policy.clone()
    }

    pub fn auth_failure_log(&self) -> Arc<Mutex<AuthFailureLog>> {
        self.auth_failure_log.clone()
    }

    pub fn auth_sessions(
        &self,
    ) -> Vec<(SessionId, Connection, Arc<Mutex<HashSet<Vec<u8>>>>)> {
        self.sessions
            .iter()
            .map(|(session_id, handle)| {
                (
                    *session_id,
                    handle.connection.clone(),
                    handle.authorized_tokens.clone(),
                )
            })
            .collect()
    }

    pub fn upstreams(&self) -> Vec<Arc<UpstreamConfig>> {
        self.upstreams.clone()
    }

    pub fn set_reconnect_sender(
        &mut self,
        sender: tokio::sync::mpsc::UnboundedSender<(TrackName, SessionId)>,
    ) {
        self.reconnect_sender = Some(sender);
    }

    pub fn reconnect_sender(
        &self,
    ) -> Option<tokio::sync::mpsc::UnboundedSender<(TrackName, SessionId)>> {
        self.reconnect_sender.clone()
    }

    pub fn has_upstream_track(&self, track: &TrackName) -> bool {
        self.upstream_tracks.contains_key(track)
    }

    pub fn add_upstream_track(&mut self, track: TrackName, session_id: SessionId) {
        self.upstream_tracks.insert(track, session_id);
    }

    pub fn add_upstream_subscription(
        &mut self,
        track: TrackName,
        subscription: UpstreamSubscription,
    ) {
        self.upstream_subscriptions.insert(track, subscription);
    }

    pub fn upstream_subscription(&self, track: &TrackName) -> Option<UpstreamSubscription> {
        self.upstream_subscriptions.get(track).cloned()
    }

    pub fn remove_upstream_subscription(&mut self, track: &TrackName) {
        self.upstream_subscriptions.remove(track);
    }

    /// Removes only the upstream publisher for a track, leaving local
    /// subscriptions untouched for a reconnect attempt.
    pub fn detach_upstream_track(&mut self, track: &TrackName, session_id: SessionId) {
        if let Some(entry) = self.tracks.get_mut(track) {
            entry
                .publishers
                .retain(|(publisher, _), _| *publisher != session_id);
        }
        if self.upstream_tracks.get(track) == Some(&session_id) {
            self.upstream_tracks.remove(track);
        }
    }

    pub fn remove_upstream_session(&mut self, session_id: SessionId) {
        self.upstream_tracks
            .retain(|_, upstream| *upstream != session_id);
    }

    pub fn add_upstream_namespace(&mut self, key: (SessionId, u64), namespace: UpstreamNamespace) {
        self.upstream_namespaces.insert(key, namespace);
    }

    pub fn remove_upstream_namespace(
        &mut self,
        key: (SessionId, u64),
    ) -> Option<UpstreamNamespace> {
        self.upstream_namespaces.remove(&key)
    }

    /// Returns the most specific upstream namespace for a local publisher.
    pub fn upstream_namespace_for(
        &self,
        session_id: SessionId,
        namespace: &[Vec<u8>],
    ) -> Option<UpstreamNamespace> {
        self.upstream_namespaces
            .values()
            .filter(|entry| {
                entry.local_session == session_id
                    && entry.namespace.len() <= namespace.len()
                    && namespace
                        .iter()
                        .zip(&entry.namespace)
                        .all(|(field, prefix)| field == prefix)
            })
            .max_by_key(|entry| entry.namespace.len())
            .cloned()
    }

    pub fn add_upstream_publish(&mut self, key: (SessionId, u64), publish: UpstreamPublish) {
        self.upstream_publishes.insert(key, publish);
    }

    pub fn upstream_publish(&self, key: (SessionId, u64)) -> Option<UpstreamPublish> {
        self.upstream_publishes.get(&key).cloned()
    }

    pub fn remove_upstream_publish(&mut self, key: (SessionId, u64)) -> Option<UpstreamPublish> {
        self.upstream_publishes.remove(&key)
    }

    pub fn upstream_publishes_for(&self, track: &TrackName) -> Vec<UpstreamPublish> {
        self.upstream_publishes
            .values()
            .filter(|publish| &publish.track == track)
            .cloned()
            .collect()
    }

    pub fn update_upstream_publish(
        &mut self,
        key: (SessionId, u64),
        forward: Option<bool>,
        priority: Option<u8>,
        group_order: Option<u8>,
    ) {
        if let Some(publish) = self.upstream_publishes.get_mut(&key) {
            if let Some(forward) = forward {
                publish.forward = forward;
            }
            if let Some(priority) = priority {
                publish.priority = priority;
            }
            if let Some(group_order) = group_order {
                publish.group_order = group_order;
            }
        }
    }

    pub fn take_upstream_publishes_for_namespace(
        &mut self,
        namespace_key: (SessionId, u64),
    ) -> Vec<UpstreamPublish> {
        let keys: Vec<(SessionId, u64)> = self
            .upstream_publishes
            .iter()
            .filter(|(_, publish)| publish.namespace_key == namespace_key)
            .map(|(key, _)| *key)
            .collect();
        keys.into_iter()
            .filter_map(|key| self.upstream_publishes.remove(&key))
            .collect()
    }

    pub fn remove_upstream_track(&mut self, track: &TrackName, session_id: SessionId) {
        if self.upstream_tracks.get(track) == Some(&session_id) {
            self.upstream_tracks.remove(track);
        }
    }

    /// Returns an upstream session that can be closed when the last local
    /// subscriber leaves. Publisher sessions are kept because they may serve
    /// other tracks.
    pub fn upstream_connection_for_cleanup(
        &mut self,
        track: &TrackName,
    ) -> Option<(SessionId, Connection)> {
        let session_id = *self.upstream_tracks.get(track)?;
        let is_namespace_publisher = self
            .namespaces
            .values()
            .any(|entry| entry.publishers.contains_key(&session_id));
        if is_namespace_publisher {
            return None;
        }
        self.upstream_tracks.remove(track);
        self.upstream_subscriptions.remove(track);
        self.sessions
            .get(&session_id)
            .map(|session| (session_id, session.connection.clone()))
    }

    pub fn next_alias(&self) -> u64 {
        self.next_alias.fetch_add(1, Ordering::Relaxed)
    }

    pub fn add_session(&mut self, id: SessionId, handle: SessionHandle) {
        self.sessions.insert(id, handle);
    }

    pub fn session_aliases(&self, session_id: SessionId) -> Option<AliasMap> {
        self.sessions
            .get(&session_id)
            .map(|session| session.aliases.clone())
    }

    /// Namespace publishers whose announced prefix matches `track`, with the
    /// request ID of the PUBLISH_NAMESPACE and the publisher connection.
    pub fn namespace_publishers_for(&self, track: &TrackName) -> Vec<(SessionId, u64, Connection)> {
        let mut publishers = Vec::new();
        for (namespace, entry) in &self.namespaces {
            if track.namespace.len() < namespace.len()
                || !track
                    .namespace
                    .iter()
                    .zip(namespace)
                    .all(|(field, prefix)| field == prefix)
            {
                continue;
            }
            for (session_id, request_id) in &entry.publishers {
                if let Some(session) = self.sessions.get(session_id) {
                    publishers.push((*session_id, *request_id, session.connection.clone()));
                }
            }
        }
        publishers
    }

    pub fn next_server_request(&self, session_id: SessionId) -> Option<u64> {
        self.sessions
            .get(&session_id)
            .map(SessionHandle::next_request)
    }

    pub fn remove_session(&mut self, id: SessionId) -> RemovedSession {
        self.sessions.remove(&id);
        self.cleanup_session(id)
    }

    /// Adds a publisher and returns true when it is the first one for the
    /// track, meaning discovery subscribers still need a PUBLISH.
    pub fn add_publisher(&mut self, track: TrackName, publisher: Publisher) -> bool {
        let key = (publisher.session_id, publisher.request_id);
        let cache_config = self.cache_config;
        let entry = self
            .tracks
            .entry(track)
            .or_insert_with(|| Track::new(cache_config));
        let first = entry.publishers.is_empty();
        entry.publishers.insert(key, publisher);
        entry.end_of_track = false;
        first
    }

    pub fn set_timeouts(
        &mut self,
        track: &TrackName,
        object_timeout: Option<Duration>,
        subgroup_timeout: Option<Duration>,
    ) {
        if let Some(entry) = self.tracks.get_mut(track) {
            if object_timeout.is_some() {
                entry.object_timeout = object_timeout;
            }
            if subgroup_timeout.is_some() {
                entry.subgroup_timeout = subgroup_timeout;
            }
        }
    }

    pub fn track_object_timeout(&self, track: &TrackName) -> Option<Duration> {
        self.tracks
            .get(track)
            .and_then(|entry| entry.object_timeout)
    }

    pub fn track_subgroup_timeout(&self, track: &TrackName) -> Option<Duration> {
        self.tracks
            .get(track)
            .and_then(|entry| entry.subgroup_timeout)
    }

    pub fn set_track_properties(
        &mut self,
        track: &TrackName,
        properties: Vec<moqumoqu::params::Entry>,
    ) {
        if let Some(entry) = self.tracks.get_mut(track)
            && (entry.properties.is_empty() || !properties.is_empty())
        {
            entry.properties = properties;
        }
    }

    pub fn track_properties(&self, track: &TrackName) -> Vec<moqumoqu::params::Entry> {
        self.tracks
            .get(track)
            .map(|entry| entry.properties.clone())
            .unwrap_or_default()
    }

    pub fn add_track_subscription(&mut self, subscription: TrackSubscription) {
        self.track_subscriptions.insert(
            (subscription.session_id, subscription.request_id),
            subscription,
        );
    }

    pub fn remove_track_subscription(&mut self, key: (SessionId, u64)) {
        self.track_subscriptions.remove(&key);
    }

    pub fn add_pending_subscription(&mut self, track: TrackName, subscription: Subscription) {
        self.pending_subscriptions.insert(
            (subscription.session_id, subscription.request_id),
            (track, subscription),
        );
    }

    pub fn remove_pending_subscription(&mut self, key: (SessionId, u64)) -> bool {
        self.pending_subscriptions.remove(&key).is_some()
    }

    /// Removes and returns the subscriptions waiting for `track`.
    pub fn take_pending_subscriptions(
        &mut self,
        track: &TrackName,
    ) -> Vec<(TrackName, Subscription)> {
        let keys: Vec<(SessionId, u64)> = self
            .pending_subscriptions
            .iter()
            .filter(|(_, (name, _))| name == track)
            .map(|(key, _)| *key)
            .collect();
        keys.into_iter()
            .filter_map(|key| self.pending_subscriptions.remove(&key))
            .collect()
    }

    pub fn has_namespace_for(&self, track: &TrackName) -> bool {
        self.namespaces.iter().any(|(namespace, entry)| {
            !entry.publishers.is_empty()
                && track.namespace.len() >= namespace.len()
                && track
                    .namespace
                    .iter()
                    .zip(namespace)
                    .all(|(field, prefix)| field == prefix)
        })
    }

    /// Returns track-discovery subscriptions whose prefix and Track Property
    /// Filters match `track`.
    pub fn track_subscriptions_for(&self, track: &TrackName) -> Vec<TrackSubscription> {
        let properties = self.track_properties(track);
        self.track_subscriptions
            .values()
            .filter(|subscription| {
                track.namespace.len() >= subscription.prefix.len()
                    && track
                        .namespace
                        .iter()
                        .zip(&subscription.prefix)
                        .all(|(field, prefix)| field == prefix)
                    && crate::filters::FilterSet::from_parameters(&subscription.parameters, None)
                        .matches_track_properties(&properties)
            })
            .cloned()
            .collect()
    }

    pub fn add_subscription(
        &mut self,
        track: &TrackName,
        subscription: Subscription,
    ) -> Result<Option<(u64, u64)>, &'static str> {
        let entry = self.tracks.get_mut(track).ok_or("track not found")?;
        if entry.publishers.is_empty() {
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

    pub fn update_subscription(
        &mut self,
        track: &TrackName,
        key: (SessionId, u64),
        forward: Option<bool>,
        subscriber_priority: Option<u8>,
        group_order: Option<u8>,
    ) {
        if let Some(entry) = self.tracks.get_mut(track)
            && let Some(subscription) = entry.subscriptions.get_mut(&key)
        {
            if let Some(forward) = forward {
                subscription.forward = forward;
            }
            if let Some(priority) = subscriber_priority {
                subscription.subscriber_priority = priority;
            }
            if let Some(order) = group_order {
                subscription.group_order = order;
            }
        }
    }

    pub fn subscriptions_for(&self, track: &TrackName) -> Vec<Subscription> {
        self.tracks
            .get(track)
            .map(|entry| entry.subscriptions.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn publishers_for(&self, track: &TrackName) -> Vec<Publisher> {
        self.tracks
            .get(track)
            .map(|entry| entry.publishers.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn add_namespace(
        &mut self,
        namespace: Vec<Vec<u8>>,
        session_id: SessionId,
        request_id: u64,
    ) {
        self.namespaces
            .entry(namespace)
            .or_default()
            .publishers
            .insert(session_id, request_id);
    }

    pub fn remove_namespace(&mut self, namespace: &[Vec<u8>], session_id: SessionId) -> bool {
        let remove = self
            .namespaces
            .get_mut(namespace)
            .map(|entry| {
                entry.publishers.remove(&session_id);
                entry.publishers.is_empty()
            })
            .unwrap_or(false);
        if remove {
            self.namespaces.remove(namespace);
        }
        remove
    }

    pub fn known_namespaces(&self) -> Vec<Vec<Vec<u8>>> {
        self.namespaces.keys().cloned().collect()
    }

    pub fn add_namespace_subscription(&mut self, subscription: NamespaceSubscription) {
        self.namespace_subscriptions.insert(
            (subscription.session_id, subscription.request_id),
            subscription,
        );
    }

    pub fn remove_namespace_subscription(&mut self, key: (SessionId, u64)) {
        self.namespace_subscriptions.remove(&key);
    }

    pub fn namespace_subscriptions(&self) -> Vec<NamespaceSubscription> {
        self.namespace_subscriptions.values().cloned().collect()
    }

    pub fn has_publisher(&self, track: &TrackName) -> bool {
        self.tracks
            .get(track)
            .is_some_and(|entry| !entry.publishers.is_empty())
    }

    pub fn tracks_for_prefix(&self, prefix: &[Vec<u8>]) -> Vec<TrackName> {
        self.tracks
            .keys()
            .filter(|track| {
                prefix.len() <= track.namespace.len()
                    && track
                        .namespace
                        .iter()
                        .zip(prefix)
                        .all(|(field, prefix)| field == prefix)
            })
            .cloned()
            .collect()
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

    /// Marks an object as seen for relay-side deduplication. Returns false for
    /// a duplicate. The history is bounded so long-lived tracks do not grow
    /// without limit.
    pub fn mark_object(&mut self, track: &TrackName, group: u64, object: u64) -> bool {
        // Keep at least as many locations as the cache can hold, so an object
        // still in the cache cannot fall out of the replay window.
        let seen_limit = self.cache_config.max_objects.max(4096);
        let Some(entry) = self.tracks.get_mut(track) else {
            return false;
        };
        let location = (group, object);
        if !entry.seen.insert(location) {
            return false;
        }
        entry.seen_order.push_back(location);
        if entry.seen_order.len() > seen_limit
            && let Some(old) = entry.seen_order.pop_front()
        {
            entry.seen.remove(&old);
        }
        // A cached payload is authoritative. Do not allow a replayed object
        // to replace it and refresh its cache timestamp.
        !entry.cache.contains(group, object)
    }

    pub fn cache_object(&mut self, track: &TrackName, object: CachedObject) {
        if let Some(entry) = self.tracks.get_mut(track) {
            if entry.cache.contains(object.group, object.object) {
                return;
            }
            let location = (object.group, object.object);
            if entry.largest.is_none_or(|current| location > current) {
                entry.largest = Some(location);
            }
            entry.cache.insert(object);
        }
    }

    /// Removes one publisher. The track ends when no publisher remains, and
    /// the returned subscriptions should then receive PUBLISH_DONE.
    pub fn end_publish(
        &mut self,
        track: &TrackName,
        session_id: SessionId,
        request_id: u64,
    ) -> Vec<Subscription> {
        let Some(entry) = self.tracks.get_mut(track) else {
            return Vec::new();
        };
        entry.publishers.remove(&(session_id, request_id));
        if entry.publishers.is_empty() {
            entry.end_of_track = true;
            entry.subscriptions.values().cloned().collect()
        } else {
            Vec::new()
        }
    }

    /// Drops TTL-expired objects and removes tracks that no longer have a
    /// publisher, subscriber or cached object.
    pub fn prune_caches(&mut self) {
        let upstream_tracks = &self.upstream_tracks;
        let mut remove = Vec::new();
        for (name, track) in &mut self.tracks {
            track.cache.evict_expired();
            if track.publishers.is_empty()
                && track.subscriptions.is_empty()
                && track.cache.is_empty()
                && !upstream_tracks.contains_key(name)
                && !self.upstream_subscriptions.contains_key(name)
            {
                remove.push(name.clone());
            }
        }
        for name in remove {
            self.tracks.remove(&name);
        }
    }

    fn cleanup_session(&mut self, session_id: SessionId) -> RemovedSession {
        let affected: Vec<TrackName> = self
            .tracks
            .iter()
            .filter(|(_, track)| {
                track
                    .publishers
                    .keys()
                    .any(|(publisher, _)| *publisher == session_id)
                    || track
                        .subscriptions
                        .values()
                        .any(|subscription| subscription.session_id == session_id)
            })
            .map(|(name, _)| name.clone())
            .collect();

        let mut removed = RemovedSession {
            namespaces: Vec::new(),
            tracks: Vec::new(),
        };

        for name in affected {
            let (publisher_gone, subscriptions, remove) = {
                let Some(track) = self.tracks.get_mut(&name) else {
                    continue;
                };
                let had_publishers = !track.publishers.is_empty();
                track
                    .publishers
                    .retain(|(publisher, _), _| *publisher != session_id);
                let last_publisher_gone = had_publishers && track.publishers.is_empty();
                let subscriptions = if last_publisher_gone {
                    track.end_of_track = true;
                    track.subscriptions.values().cloned().collect()
                } else {
                    Vec::new()
                };
                track
                    .subscriptions
                    .retain(|_, subscription| subscription.session_id != session_id);
                let remove = track.publishers.is_empty() && track.subscriptions.is_empty();
                (last_publisher_gone, subscriptions, remove)
            };
            if publisher_gone {
                removed.tracks.push((name.clone(), subscriptions));
            }
            if remove {
                self.tracks.remove(&name);
            }
        }

        let namespaces: Vec<Vec<Vec<u8>>> = self
            .namespaces
            .iter()
            .filter(|(_, entry)| entry.publishers.contains_key(&session_id))
            .map(|(namespace, _)| namespace.to_vec())
            .collect();
        for namespace in namespaces {
            if self.remove_namespace(&namespace, session_id) {
                removed.namespaces.push(namespace);
            }
        }
        self.namespace_subscriptions
            .retain(|(subscriber, _), _| *subscriber != session_id);
        self.track_subscriptions
            .retain(|(subscriber, _), _| *subscriber != session_id);
        self.pending_subscriptions
            .retain(|(subscriber, _), _| *subscriber != session_id);
        self.remove_upstream_session(session_id);
        let namespaces: Vec<UpstreamNamespace> = self
            .upstream_namespaces
            .values()
            .filter(|namespace| namespace.local_session == session_id)
            .cloned()
            .collect();
        for namespace in namespaces {
            namespace.connection.close(0u32.into(), b"session closed");
        }
        self.upstream_namespaces
            .retain(|(session, _), _| *session != session_id);
        self.upstream_publishes
            .retain(|(session, _), _| *session != session_id);
        removed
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
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        assert!(state.tracks.contains_key(&track));
        let removed = state.cleanup_session(1);
        assert!(!state.tracks.contains_key(&track));
        assert_eq!(removed.tracks.len(), 1);
    }
    #[test]
    fn cache_updates_status_and_fetch() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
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
                received_at: std::time::Instant::now(),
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
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        assert!(state.end_publish(&track, 1, 0).is_empty());
        let result = state.fetch(&track, None).unwrap();
        assert!(result.end_of_track);
    }

    #[test]
    fn track_stays_live_until_every_publisher_ends() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        for (session_id, request_id) in [(1, 0), (2, 0)] {
            state.add_publisher(
                track.clone(),
                Publisher {
                    session_id,
                    request_id,
                    control: None,
                },
            );
        }
        assert!(state.has_publisher(&track));
        assert!(state.end_publish(&track, 1, 0).is_empty());
        assert!(state.has_publisher(&track));
        assert!(!state.fetch(&track, None).unwrap().end_of_track);
        assert!(state.end_publish(&track, 2, 0).is_empty());
        assert!(!state.has_publisher(&track));
        assert!(state.fetch(&track, None).unwrap().end_of_track);
    }

    #[test]
    fn cleanup_keeps_a_track_with_another_publisher() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        for (session_id, request_id) in [(1, 0), (2, 0)] {
            state.add_publisher(
                track.clone(),
                Publisher {
                    session_id,
                    request_id,
                    control: None,
                },
            );
        }
        let removed = state.cleanup_session(1);
        assert!(removed.tracks.is_empty());
        assert!(state.has_publisher(&track));
    }

    #[test]
    fn namespace_lookup_requires_a_published_prefix() {
        let mut state = RelayState::new();
        let track = TrackName::new(
            vec![b"moqumoqu".to_vec(), b"room".to_vec()],
            b"video".to_vec(),
        );
        assert!(!state.has_namespace_for(&track));
        state.add_namespace(vec![b"other".to_vec()], 1, 0);
        assert!(!state.has_namespace_for(&track));
        state.add_namespace(vec![b"moqumoqu".to_vec()], 1, 0);
        assert!(state.has_namespace_for(&track));
    }
    #[test]
    fn duplicate_objects_are_detected() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        assert!(state.mark_object(&track, 5, 0));
        assert!(!state.mark_object(&track, 5, 0));
        assert!(state.mark_object(&track, 5, 1));
    }
    #[test]
    fn duplicate_object_does_not_replace_cached_payload() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        assert!(state.mark_object(&track, 5, 0));
        state.cache_object(
            &track,
            CachedObject {
                group: 5,
                object: 0,
                subgroup_id: None,
                priority: 128,
                properties: bytes::Bytes::new(),
                payload: bytes::Bytes::from_static(b"original"),
                datagram: true,
                received_at: std::time::Instant::now(),
            },
        );
        // A replayed object is rejected before cache insertion.
        assert!(!state.mark_object(&track, 5, 0));
        state.cache_object(
            &track,
            CachedObject {
                group: 5,
                object: 0,
                subgroup_id: None,
                priority: 128,
                properties: bytes::Bytes::new(),
                payload: bytes::Bytes::from_static(b"replay"),
                datagram: true,
                received_at: std::time::Instant::now(),
            },
        );
        let fetched = state.fetch(&track, None).unwrap();
        assert_eq!(fetched.objects.len(), 1);
        assert_eq!(fetched.objects[0].payload, b"original"[..]);
    }

    #[test]
    fn cached_object_is_not_forwarded_again() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        state.cache_object(
            &track,
            CachedObject {
                group: 7,
                object: 0,
                subgroup_id: None,
                priority: 128,
                properties: bytes::Bytes::new(),
                payload: bytes::Bytes::from_static(b"cached"),
                datagram: true,
                received_at: std::time::Instant::now(),
            },
        );
        assert!(!state.mark_object(&track, 7, 0));
    }

    #[test]
    fn first_publisher_flags_discovery_announcement() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        assert!(state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 2,
                control: None,
            },
        ));
        assert!(!state.add_publisher(
            track,
            Publisher {
                session_id: 2,
                request_id: 2,
                control: None,
            },
        ));
    }
    #[test]
    fn prune_removes_empty_ended_tracks() {
        let mut state = RelayState::new();
        let track = TrackName::new(vec![b"moqumoqu".to_vec()], b"video".to_vec());
        state.add_publisher(
            track.clone(),
            Publisher {
                session_id: 1,
                request_id: 0,
                control: None,
            },
        );
        state.end_publish(&track, 1, 0);
        assert!(state.tracks.contains_key(&track));
        state.prune_caches();
        assert!(!state.tracks.contains_key(&track));
    }
}
