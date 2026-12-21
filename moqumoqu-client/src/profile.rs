//! Explicit client security profiles.
//!
//! The default home/M5Stack profile is [`ClientProfile::LocalPinned`]: TLS 1.3
//! with the MOQT ALPN and exact pinning of the relay leaf certificate (no
//! wall-clock validity check). The development-only [`ClientProfile::InsecureDev`]
//! variant is compiled in only with the `insecure-dev` Cargo feature and
//! disables certificate verification; it must never be enabled by default.

/// Security profile for a MOQT client connection.
///
/// The profile selects how the relay is authenticated. Resource limits
/// (object sizes, stream windows and timeouts) remain explicit transport and
/// stream-reader arguments so Basic and Tab5 can use different device budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClientProfile<'a> {
    /// Default home-LAN/M5Stack profile: TLS 1.3 and exact pinned relay
    /// certificate. Certificate validity time is not checked.
    LocalPinned { cert_der: &'a [u8] },
    /// Development-only: TLS 1.3 without peer certificate verification.
    ///
    /// Available only with the `insecure-dev` feature and logs a warning when
    /// used. Never use this outside local debugging.
    #[cfg(feature = "insecure-dev")]
    InsecureDev,
}

impl<'a> ClientProfile<'a> {
    /// Selects the default pinned-relay profile.
    pub const fn local_pinned(cert_der: &'a [u8]) -> Self {
        Self::LocalPinned { cert_der }
    }

    /// Selects the explicit development-only unverified profile.
    #[cfg(feature = "insecure-dev")]
    pub const fn insecure_dev() -> Self {
        Self::InsecureDev
    }
}
