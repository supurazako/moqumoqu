//! Minimal MOQT (draft-22) message encoding and decoding.
//!
//! The wire format follows draft-ietf-moq-transport-22. Control messages,
//! subgroup streams, object datagrams, and FETCH streams are covered.

pub mod control;
pub mod data;
pub mod datagram;
pub mod fetch;
pub mod params;
pub mod varint;

/// The MOQT version string used for ALPN.
pub const ALPN: &[u8] = b"moqt-22";

/// Returned when more bytes are needed to finish decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeedMore;

/// A decoding failure that is not just missing bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidData;

pub type DecodeResult<T> = Result<T, NeedMore>;

impl std::fmt::Display for NeedMore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not enough bytes to decode the message")
    }
}

impl std::error::Error for NeedMore {}
