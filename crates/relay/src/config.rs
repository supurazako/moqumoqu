//! Relay configuration shared by the server and upstream client code.

use std::net::SocketAddr;
use std::time::Duration;

/// A relay or publisher that the local relay can subscribe to.
#[derive(Clone)]
pub struct UpstreamConfig {
    pub addr: SocketAddr,
    /// TLS server name and the AUTHORITY sent in SETUP.
    pub authority: String,
    /// Also publish local namespaces and tracks to this upstream relay.
    pub publish: bool,
    /// Shared client config, including the TLS resumption store.
    pub client_config: noq::ClientConfig,
}

/// Per-track object cache limits. A zero TTL disables expiry.
#[derive(Clone, Copy, Debug)]
pub struct CacheConfig {
    pub max_objects: usize,
    pub max_bytes: usize,
    pub ttl: Option<Duration>,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_objects: 600,
            max_bytes: 4 * 1024 * 1024,
            ttl: Some(Duration::from_secs(30)),
        }
    }
}
