#[tokio::main(flavor = "current_thread")]
async fn main() {
    let server_identity = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .expect("Failed to generate test certificate");

    let server_cert = server_identity.cert.der().clone();
    let private_key = server_identity
        .signing_key
        .serialize_der()
        .try_into()
        .expect("Failed to parse private key");

    let server_config = noq::ServerConfig::with_single_cert(vec![server_cert], private_key)
        .expect("Failed to configure QUIC server");

    let bind_addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:14433".to_owned())
        .parse()
        .expect("Invalid bind address");
    let endpoint =
        noq::Endpoint::server(server_config, bind_addr).expect("Failed to open QUIC endpoint");

    std::fs::write(
        "target/quic_probe_cert.der",
        server_identity.cert.der().as_ref(),
    )
    .expect("Failed to write test certificate");

    println!(
        "Listening on {}",
        endpoint.local_addr().expect("Failed to get local address")
    );

    let incoming = endpoint.accept().await.expect("Endpoint closed");
    let connection = incoming.await.expect("QUIC handshake failed");
    println!("QUIC connection established");
    let _ = connection.closed().await;
}
