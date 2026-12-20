#![forbid(unsafe_code)]
//! Reusable MOQT client foundation over raw QUIC (`noq`).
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
pub mod reset;
pub mod session;
pub mod stream;
pub mod tls;
