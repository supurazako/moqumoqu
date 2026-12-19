//! HMAC reset-protection key used by `noq` endpoints.

use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;

/// Random 64-byte key for QUIC stateless reset protection.
pub struct ResetKey([u8; 64]);

impl ResetKey {
    /// Generates a new random key.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut key = [0u8; 64];
        getrandom::fill(&mut key)?;
        Ok(Self(key))
    }

    /// Wraps caller-provided key bytes.
    pub fn from_bytes(key: [u8; 64]) -> Self {
        Self(key)
    }

    fn mac(&self, data: &[u8]) -> hmac::Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("HMAC accepts any key length");
        mac.update(data);
        mac
    }
}

impl std::fmt::Debug for ResetKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ResetKey([REDACTED])")
    }
}

impl noq::crypto::HmacKey for ResetKey {
    fn sign(&self, data: &[u8], signature_out: &mut [u8]) {
        signature_out.copy_from_slice(&self.mac(data).finalize().into_bytes());
    }

    fn signature_len(&self) -> usize {
        32
    }

    fn verify(&self, data: &[u8], signature: &[u8]) -> Result<(), noq::crypto::CryptoError> {
        self.mac(data)
            .verify_slice(signature)
            .map_err(|_| noq::crypto::CryptoError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noq::crypto::HmacKey as _;

    #[test]
    fn signs_and_verifies() {
        let key = ResetKey::from_bytes([7; 64]);
        let mut signature = [0u8; 32];
        key.sign(b"moqt", &mut signature);
        assert!(key.verify(b"moqt", &signature).is_ok());
        assert!(key.verify(b"other", &signature).is_err());
    }
}
