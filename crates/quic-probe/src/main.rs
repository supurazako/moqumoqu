#[tokio::main(flavor = "current_thread")]
async fn main() {
    let server_cert = std::fs::read("target/quic-identity/server-cert.der")
        .expect("Failed to read server certificate");
    let private_key = std::fs::read("target/quic-identity/server-key.der")
        .expect("Failed to read server key")
        .try_into()
        .expect("Failed to parse server key");

    let server_config = noq::ServerConfig::with_single_cert(vec![server_cert.into()], private_key)
        .expect("Failed to configure QUIC server");

    let bind_addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:14433".to_owned())
        .parse()
        .expect("Invalid bind address");
    let endpoint =
        noq::Endpoint::server(server_config, bind_addr).expect("Failed to open QUIC endpoint");

    println!(
        "Listening on {}",
        endpoint.local_addr().expect("Failed to get local address")
    );

    loop {
        let incoming = endpoint.accept().await.expect("Endpoint closed");
        let connection = incoming.await.expect("QUIC handshake failed");
        println!("QUIC connection established");
        let _ = connection.closed().await;
    }
}
