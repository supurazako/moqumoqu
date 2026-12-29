//! Host-side live streaming demo: a generated JPEG stream over MOQT.

use std::{error::Error, net::SocketAddr, sync::Arc, time::Duration};

use image::{ColorType, ImageBuffer, Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use moqumoqu_client::{ClientProfile, connect::ConnectOptions, session::Session};

pub const NAMESPACE: &str = "demo";
pub const TRACK: &str = "live";
pub const MAX_OBJECT_BYTES: usize = 64 * 1024;
pub const MAX_BUFFER_BYTES: usize = 256 * 1024;

pub fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Connect with the pinned relay certificate (or managed profile when an
/// auth token is configured).
pub async fn connect_session(
    relay: SocketAddr,
    cert_der: Vec<u8>,
    auth_token: &str,
) -> Result<Session, Box<dyn Error + Send + Sync>> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let transport = noq::TransportConfig::default();
    let profile = if auth_token.is_empty() {
        ClientProfile::local_pinned(&cert_der)
    } else {
        ClientProfile::managed(&cert_der, auth_token.as_bytes())
    };
    let session = Session::connect_with_limits(
        ConnectOptions {
            server_addr: relay,
            server_name: "localhost",
            profile,
            provider,
            transport,
            handshake_timeout: Duration::from_secs(10),
        },
        MAX_OBJECT_BYTES,
        MAX_BUFFER_BYTES,
    )
    .await?;
    Ok(session)
}

/// Encode a copyright-free moving test pattern as a JPEG.
pub fn encode_test_frame(
    width: u32,
    height: u32,
    frame: u64,
) -> Result<Vec<u8>, image::ImageError> {
    let image: RgbImage = ImageBuffer::from_fn(width, height, |x, y| {
        let bars = [
            Rgb([235, 235, 235]),
            Rgb([235, 235, 40]),
            Rgb([40, 235, 235]),
            Rgb([40, 235, 40]),
            Rgb([235, 40, 235]),
            Rgb([235, 40, 40]),
            Rgb([40, 40, 235]),
        ];
        let split = height * 3 / 4;
        let mut pixel = if y < split {
            let bar = (x * bars.len() as u32 / width) as usize;
            bars[bar.min(bars.len() - 1)]
        } else {
            let level = (220 - ((x + y + (frame * 4) as u32) % 200)) as u8;
            Rgb([level, level, level])
        };
        // A white bar and a thin horizontal marker make motion obvious.
        let cursor_x = (frame as u32 * 11) % width;
        let cursor_y = (frame as u32 * 5) % height;
        if x.abs_diff(cursor_x) < 10 || y.abs_diff(cursor_y) < 2 {
            pixel = Rgb([255, 255, 255]);
        }
        pixel
    });
    let mut jpeg = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, 70);
    encoder.encode(image.as_raw(), width, height, ColorType::Rgb8)?;
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_jpeg_frames() {
        let frame = encode_test_frame(320, 180, 0).unwrap();
        assert!(frame.len() < MAX_OBJECT_BYTES);
        assert_eq!(&frame[..2], &[0xff, 0xd8]);
        assert_eq!(&frame[frame.len() - 2..], &[0xff, 0xd9]);
        let later = encode_test_frame(320, 180, 1).unwrap();
        assert_ne!(frame, later);
    }
}
