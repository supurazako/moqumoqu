//! Host-only WebTransport gateway for the local MOQT relay.

use std::error::Error;
use std::net::SocketAddr;

use webtransport_gateway::{GatewayConfig, run};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    env_logger::init();
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("could not install the gateway crypto provider");
    let mut bind = "127.0.0.1:14435".to_string();
    let mut cert_file = None;
    let mut key_file = None;
    let mut relay = "127.0.0.1:14440".to_string();
    let mut relay_cert_file = None;
    let mut relay_authority = "localhost".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs a value")?,
            "--cert-file" => cert_file = Some(args.next().ok_or("--cert-file needs a value")?),
            "--key-file" => key_file = Some(args.next().ok_or("--key-file needs a value")?),
            "--relay" => relay = args.next().ok_or("--relay needs a value")?,
            "--relay-cert-file" => {
                relay_cert_file = Some(args.next().ok_or("--relay-cert-file needs a value")?)
            }
            "--relay-authority" => {
                relay_authority = args.next().ok_or("--relay-authority needs a value")?
            }
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }
    let config = GatewayConfig {
        bind: bind.parse::<SocketAddr>()?,
        cert_file: cert_file.ok_or("--cert-file is required")?,
        key_file: key_file.ok_or("--key-file is required")?,
        relay: relay.parse::<SocketAddr>()?,
        relay_cert_file: relay_cert_file.ok_or("--relay-cert-file is required")?,
        relay_authority,
    };
    run(config).await
}

fn print_usage() {
    eprintln!(
        "usage: webtransport-gateway --cert-file <pem> --key-file <pem> \\
         --relay-cert-file <der> [--bind <addr:port>] [--relay <addr:port>] \\
         [--relay-authority <name>]"
    );
}
