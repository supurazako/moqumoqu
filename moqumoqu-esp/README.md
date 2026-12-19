# moqumoqu-esp

ESP-IDF-specific transport foundation for `moqumoqu` clients.

Currently provides the hardware AES-128-GCM QUIC `CryptoProvider`
(`quic_crypto_provider::provider()`), used by firmware targets. This crate is
excluded from the host workspace and built as a path dependency of firmware
crates for ESP32 targets.
