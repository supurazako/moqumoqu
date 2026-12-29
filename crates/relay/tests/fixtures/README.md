# Test-only relay identity

`test-cert.pem` and `test-only-key.pem` are throwaway localhost certificates used
only by `crates/relay/tests/endpoint_security.rs` to start an ephemeral local relay.
They are not used by the demo relay or any deployment. The private key is
checked in intentionally so `cargo test` does not depend on `openssl` at
runtime.
