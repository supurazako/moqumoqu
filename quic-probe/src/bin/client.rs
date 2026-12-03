#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cert_bytes = std::fs::read("target/quic-identity/server-cert.der")
        .expect("Failed to read server certificate");

    let mut trusted_certs = rustls::RootCertStore::empty();
    trusted_certs
        .add(cert_bytes.into())
        .expect("Failed to trust server certificate");

    let client_config =
        noq::ClientConfig::with_root_certificates(std::sync::Arc::new(trusted_certs))
            .expect("Failed to configure QUIC client");

    let local_addr = "127.0.0.1:0".parse().expect("Invalid local address");
    let mut endpoint =
        noq::Endpoint::client(local_addr).expect("Failed to open QUIC client endpoint");
    endpoint.set_default_client_config(client_config);

    let server_addr = "127.0.0.1:14433".parse().expect("Invalid server address");
    let connection = endpoint
        .connect(server_addr, "localhost")
        .expect("Failed to start QUIC connection")
        .await
        .expect("QUIC handshake failed");

    println!("QUIC connection established");
    connection.close(0u8.into(), b"probe complete");
    endpoint.wait_all_draining().await;
}
