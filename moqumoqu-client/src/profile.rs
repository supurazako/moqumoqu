//! Explicit client security profiles.
//!
//! The default home/M5Stack profile is [`ClientProfile::LocalPinned`]: TLS 1.3
//! with the MOQT ALPN and exact pinning of the relay leaf certificate (no
//! wall-clock validity check). The development-only [`ClientProfile::InsecureDev`]
//! variant is compiled in only with the `insecure-dev` Cargo feature and
//! disables certificate verification; it must never be enabled by default.
//!
//! [`ClientProfile::Managed`] adds an application-layer bearer token for
//! relays using scoped-token authorization while keeping the pinned TLS leaf.
//! Send the token with [`ClientProfile::auth_token`] in request parameters.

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
    /// Managed relay profile: exact pinned relay leaf plus an application
    /// bearer token for request authorization. Make sure the token is non-empty
    /// (`tls_config` rejects an empty token).
    Managed {
        cert_der: &'a [u8],
        auth_token: &'a [u8],
    },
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

    /// Selects the pinned-relay plus scoped bearer-token profile.
    pub const fn managed(cert_der: &'a [u8], auth_token: &'a [u8]) -> Self {
        Self::Managed {
            cert_der,
            auth_token,
        }
    }

    /// Returns the bearer token configured for a managed profile.
    pub const fn auth_token(&self) -> Option<&'a [u8]> {
        match self {
            Self::LocalPinned { .. } => None,
            Self::Managed { auth_token, .. } => Some(*auth_token),
            #[cfg(feature = "insecure-dev")]
            Self::InsecureDev => None,
        }
    }

    /// Selects the explicit development-only unverified profile.
    #[cfg(feature = "insecure-dev")]
    pub const fn insecure_dev() -> Self {
        Self::InsecureDev
    }
}
