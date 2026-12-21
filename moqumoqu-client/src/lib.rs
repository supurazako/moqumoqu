#![forbid(unsafe_code)]
//! Explicit client security profiles and QUIC connection bootstrap.
//!
//! The default home/M5Stack profile is [`ClientProfile::LocalPinned`]: TLS 1.3
//! with the MOQT ALPN and exact pinning of the relay leaf certificate (no
//! wall-clock validity check). [`ClientProfile::Managed`] keeps that pinned
//! leaf and adds a bearer token for scoped-token relay authorization. The
//! development-only [`ClientProfile::InsecureDev`] variant is compiled in
//! only with the `insecure-dev` Cargo feature and disables certificate
//! verification; it must never be enabled by default.
//!
//! Protocol encoding and decoding live in the `moqumoqu` crate. This crate adds
//! the transport-agnostic pieces every MOQT client needs: certificate pinning,
//! QUIC endpoint bootstrap, control message stream framing, and incremental
//! subgroup/object stream decoding.
//!
//! Track names, namespace policy, media decoding, display/audio output and
//! synchronization scheduling stay in the application.

pub mod connect;
pub mod control;
pub mod profile;
pub mod reset;
pub mod session;
pub mod stream;
pub mod tls;

pub use profile::ClientProfile;
