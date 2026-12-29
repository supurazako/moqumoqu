//! Custom CryptoProvider that wraps rustls-rustcrypto with QUIC support.
//! From n0-computer/iroh-esp32-examples, server-esp32/src/quic_crypto_provider.rs.
//! See ../../../firmware/LICENSE-iroh-esp32-examples.
//!
//! rustls-rustcrypto provides TLS 1.3 cipher suites but leaves `quic: None`.
//! This module adds QUIC header protection and packet encryption for
//! AES-128-GCM. The QUIC packet path uses the ESP32's hardware AES/GCM;
//! the TLS record layer still uses rustls-rustcrypto.
//! Stripped down for ESP32: AES-128-GCM only, X25519 only — no ChaCha20, no NIST curves.

use std::sync::Mutex;

use esp_idf_svc::sys::{
    MBEDTLS_AES_ENCRYPT, MBEDTLS_GCM_ENCRYPT, esp_aes_context, esp_aes_crypt_ecb, esp_aes_free,
    esp_aes_gcm_auth_decrypt, esp_aes_gcm_crypt_and_tag, esp_aes_gcm_free, esp_aes_gcm_init,
    esp_aes_gcm_setkey, esp_aes_init, esp_aes_setkey, esp_gcm_context,
    mbedtls_cipher_id_t_MBEDTLS_CIPHER_ID_AES,
};
use rustls::crypto::cipher::{AeadKey, Iv};
use rustls::crypto::{CipherSuiteCommon, CryptoProvider};
use rustls::{CipherSuite, SupportedCipherSuite, Tls13CipherSuite, quic};

/// Build a CryptoProvider based on rustls-rustcrypto with QUIC support.
///
/// Only offers AES-128-GCM (no ChaCha20-Poly1305) to minimize binary size.
pub fn provider() -> CryptoProvider {
    let base = rustls_rustcrypto::provider();

    // Only keep AES-128-GCM with our QUIC implementation — drop all other cipher suites
    // to save binary size (ChaCha20-Poly1305 adds ~14KB+).
    let cipher_suites: Vec<SupportedCipherSuite> = base
        .cipher_suites
        .iter()
        .filter_map(|suite| match suite {
            SupportedCipherSuite::Tls13(tls13)
                if tls13.common.suite == CipherSuite::TLS13_AES_128_GCM_SHA256 =>
            {
                Some(SupportedCipherSuite::Tls13(QUIC_AES_128_GCM))
            }
            _ => None,
        })
        .collect();

    // Keep only X25519 — drop P-256 and P-384 to save binary size.
    // iroh uses ed25519/X25519 for node identity, no need for NIST curves.
    let kx_groups = base
        .kx_groups
        .into_iter()
        .filter(|g| g.name() == rustls::NamedGroup::X25519)
        .collect();

    CryptoProvider {
        cipher_suites,
        kx_groups,
        ..base
    }
}

// --- AES-128-GCM with QUIC support ---

static QUIC_AES_128_GCM: &Tls13CipherSuite = {
    #[allow(unreachable_patterns)]
    match &rustls_rustcrypto::TLS13_AES_128_GCM_SHA256 {
        SupportedCipherSuite::Tls13(inner) => &Tls13CipherSuite {
            common: CipherSuiteCommon {
                suite: inner.common.suite,
                hash_provider: inner.common.hash_provider,
                confidentiality_limit: inner.common.confidentiality_limit,
            },
            hkdf_provider: inner.hkdf_provider,
            aead_alg: inner.aead_alg,
            quic: Some(&Aes128GcmQuic),
        },
        _ => unreachable!(),
    }
};

struct Aes128GcmQuic;

impl quic::Algorithm for Aes128GcmQuic {
    fn packet_key(&self, key: AeadKey, iv: Iv) -> Box<dyn quic::PacketKey> {
        Box::new(Aes128GcmPacketKey::new(key, iv))
    }

    fn header_protection_key(&self, key: AeadKey) -> Box<dyn quic::HeaderProtectionKey> {
        Box::new(AesHeaderProtectionKey::new(key))
    }

    fn aead_key_len(&self) -> usize {
        16 // AES-128 key size
    }
}

/// QUIC Header Protection using AES-ECB (RFC 9001, Section 5.4.3).
struct AesHeaderProtectionKey {
    aes: Mutex<AesContext>,
}

impl AesHeaderProtectionKey {
    fn new(key: AeadKey) -> Self {
        Self {
            aes: Mutex::new(AesContext::new(key.as_ref())),
        }
    }

    fn mask(&self, sample: &[u8]) -> Result<[u8; 5], rustls::Error> {
        if sample.len() < 16 {
            return Err(rustls::Error::General(
                "short header protection sample".into(),
            ));
        }
        let mut block = [0u8; 16];
        block.copy_from_slice(&sample[..16]);

        let mut aes = self.aes.lock().unwrap();
        let mut output = [0u8; 16];
        let result = unsafe {
            esp_aes_crypt_ecb(
                &mut aes.context,
                MBEDTLS_AES_ENCRYPT as i32,
                block.as_ptr(),
                output.as_mut_ptr(),
            )
        };
        if result != 0 {
            return Err(rustls::Error::General("AES-ECB failed".into()));
        }

        let mut mask = [0u8; 5];
        mask.copy_from_slice(&output[..5]);
        Ok(mask)
    }
}

impl quic::HeaderProtectionKey for AesHeaderProtectionKey {
    fn encrypt_in_place(
        &self,
        sample: &[u8],
        first: &mut u8,
        packet_number: &mut [u8],
    ) -> Result<(), rustls::Error> {
        let mask = self.mask(sample)?;
        apply_header_mask(&mask, first, packet_number, false);
        Ok(())
    }

    fn decrypt_in_place(
        &self,
        sample: &[u8],
        first: &mut u8,
        packet_number: &mut [u8],
    ) -> Result<(), rustls::Error> {
        let mask = self.mask(sample)?;
        apply_header_mask(&mask, first, packet_number, true);
        Ok(())
    }

    #[inline]
    fn sample_len(&self) -> usize {
        16
    }
}

/// Hardware AES block context used for header protection.
struct AesContext {
    context: esp_aes_context,
}

// The context is only touched while the Mutex is held.
unsafe impl Send for AesContext {}

impl AesContext {
    fn new(key: &[u8]) -> Self {
        let mut context = esp_aes_context::default();
        unsafe {
            esp_aes_init(&mut context);
            let result = esp_aes_setkey(&mut context, key.as_ptr(), 128);
            assert_eq!(result, 0, "esp_aes_setkey failed");
        }
        Self { context }
    }
}

impl Drop for AesContext {
    fn drop(&mut self) {
        unsafe { esp_aes_free(&mut self.context) };
    }
}

/// Hardware AES-GCM context. Decryption needs a separate output buffer on the
/// ESP32, so a reusable scratch buffer lives next to the context.
struct GcmContext {
    context: esp_gcm_context,
    scratch: Vec<u8>,
}

// The context is only touched while the Mutex is held.
unsafe impl Send for GcmContext {}

impl GcmContext {
    fn new(key: &[u8]) -> Self {
        let mut context = esp_gcm_context::default();
        unsafe {
            esp_aes_gcm_init(&mut context);
            let result = esp_aes_gcm_setkey(
                &mut context,
                mbedtls_cipher_id_t_MBEDTLS_CIPHER_ID_AES,
                key.as_ptr(),
                128,
            );
            assert_eq!(result, 0, "esp_aes_gcm_setkey failed");
        }
        Self {
            context,
            scratch: Vec::new(),
        }
    }
}

impl Drop for GcmContext {
    fn drop(&mut self) {
        unsafe { esp_aes_gcm_free(&mut self.context) };
    }
}

/// QUIC Packet Key using the ESP32 hardware AES-128-GCM.
struct Aes128GcmPacketKey {
    iv: Iv,
    gcm: Mutex<GcmContext>,
}

impl Aes128GcmPacketKey {
    fn new(key: AeadKey, iv: Iv) -> Self {
        Self {
            iv,
            gcm: Mutex::new(GcmContext::new(key.as_ref())),
        }
    }

    fn encrypt(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        payload: &mut [u8],
    ) -> Result<quic::Tag, rustls::Error> {
        let mut tag = [0u8; 16];
        let mut gcm = self.gcm.lock().unwrap();
        // Encryption may run in place on the ESP32.
        let ptr = payload.as_mut_ptr();
        let result = unsafe {
            esp_aes_gcm_crypt_and_tag(
                &mut gcm.context,
                MBEDTLS_GCM_ENCRYPT as i32,
                payload.len(),
                nonce.as_ptr(),
                nonce.len(),
                aad.as_ptr(),
                aad.len(),
                ptr,
                ptr,
                tag.len(),
                tag.as_mut_ptr(),
            )
        };
        if result != 0 {
            return Err(rustls::Error::EncryptError);
        }
        Ok(quic::Tag::from(&tag[..]))
    }

    fn decrypt<'a>(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        payload: &'a mut [u8],
    ) -> Result<&'a [u8], rustls::Error> {
        let payload_len = payload
            .len()
            .checked_sub(16)
            .ok_or(rustls::Error::DecryptError)?;
        let (message, tag) = payload.split_at_mut(payload_len);

        let mut gcm = self.gcm.lock().unwrap();
        if gcm.scratch.len() < message.len() {
            gcm.scratch.resize(message.len(), 0);
        }
        let result = unsafe {
            esp_aes_gcm_auth_decrypt(
                &mut gcm.context,
                message.len(),
                nonce.as_ptr(),
                nonce.len(),
                aad.as_ptr(),
                aad.len(),
                tag.as_ptr(),
                tag.len(),
                message.as_ptr(),
                gcm.scratch.as_mut_ptr(),
            )
        };
        if result != 0 {
            return Err(rustls::Error::DecryptError);
        }
        message.copy_from_slice(&gcm.scratch[..message.len()]);
        Ok(&payload[..payload_len])
    }
}

impl quic::PacketKey for Aes128GcmPacketKey {
    fn encrypt_in_place(
        &self,
        packet_number: u64,
        aad: &[u8],
        payload: &mut [u8],
    ) -> Result<quic::Tag, rustls::Error> {
        let nonce = rustls::crypto::cipher::Nonce::new(&self.iv, packet_number).0;
        self.encrypt(&nonce, aad, payload)
    }

    fn encrypt_in_place_for_path(
        &self,
        path_id: u32,
        packet_number: u64,
        aad: &[u8],
        payload: &mut [u8],
    ) -> Result<quic::Tag, rustls::Error> {
        let nonce = rustls::crypto::cipher::Nonce::for_path(path_id, &self.iv, packet_number).0;
        self.encrypt(&nonce, aad, payload)
    }

    fn decrypt_in_place<'a>(
        &self,
        packet_number: u64,
        aad: &[u8],
        payload: &'a mut [u8],
    ) -> Result<&'a [u8], rustls::Error> {
        let nonce = rustls::crypto::cipher::Nonce::new(&self.iv, packet_number).0;
        self.decrypt(&nonce, aad, payload)
    }

    fn decrypt_in_place_for_path<'a>(
        &self,
        path_id: u32,
        packet_number: u64,
        aad: &[u8],
        payload: &'a mut [u8],
    ) -> Result<&'a [u8], rustls::Error> {
        let nonce = rustls::crypto::cipher::Nonce::for_path(path_id, &self.iv, packet_number).0;
        self.decrypt(&nonce, aad, payload)
    }

    #[inline]
    fn tag_len(&self) -> usize {
        16 // GCM tag is 16 bytes
    }

    fn integrity_limit(&self) -> u64 {
        // RFC 9001, Section 6.6
        1 << 52
    }

    fn confidentiality_limit(&self) -> u64 {
        // RFC 9001, Section 6.6
        1 << 23
    }
}

// --- Shared helpers ---

/// Apply header protection following RFC 9001, Section 5.4.1.
///
/// `masked` indicates whether the first byte is currently HP-masked:
/// - `false` for encrypt (first byte is plaintext, about to be masked)
/// - `true` for decrypt (first byte is masked, about to be unmasked)
///
/// This determines `pn_len` from the plaintext first byte and only XORs
/// that many packet-number bytes, matching ring's behavior.
fn apply_header_mask(mask: &[u8; 5], first: &mut u8, packet_number: &mut [u8], masked: bool) {
    let bits = if *first & 0x80 == 0x80 {
        0x0f // Long header: mask lower 4 bits
    } else {
        0x1f // Short header: mask lower 5 bits
    };

    // Determine the plaintext first byte to read pn_len
    let first_plain = if masked {
        *first ^ (mask[0] & bits) // Unmask to read pn_len
    } else {
        *first // Already plaintext
    };
    let pn_len = (first_plain & 0x03) as usize + 1;

    // Apply mask to first byte
    *first ^= mask[0] & bits;

    // Apply mask only to the actual packet number bytes
    for (b, m) in packet_number.iter_mut().zip(&mask[1..]).take(pn_len) {
        *b ^= m;
    }
}
