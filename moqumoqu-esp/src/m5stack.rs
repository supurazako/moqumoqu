//! Small text notifications on a board-provided display and speaker.
use crate::Device;
use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::Rgb565,
    prelude::*,
    text::{Baseline, Text},
};
use moqumoqu_client::session::{Session, Subscription};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct M5Stack<'a> {
    device: Device,
    display: Display<'a>,
    speaker: Speaker<'a>,
}

impl<'a> M5Stack<'a> {
    /// Board adapters provide the hardware. The application owns the session.
    pub fn new<D: DrawTarget<Color = Rgb565> + 'a>(
        device: Device,
        mut screen: D,
        mut present: impl FnMut() -> Result<()> + 'a,
        beep: impl FnMut() -> Result<()> + 'a,
    ) -> Self {
        let print = move |message: &str| {
            screen
                .clear(Rgb565::BLACK)
                .map_err(|_| "display clear failed")?;
            let size = screen.bounding_box().size;
            let columns = (size.width / 10).max(1) as usize;
            let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
            let mut row = 0;
            'lines: for line in message.split('\n') {
                let mut chars = line.trim_end_matches('\r').chars().peekable();
                loop {
                    if row >= size.height / 20 {
                        break 'lines;
                    }
                    let part: String = chars.by_ref().take(columns).collect();
                    Text::with_baseline(
                        &part,
                        Point::new(0, (row * 20) as i32),
                        style,
                        Baseline::Top,
                    )
                    .draw(&mut screen)
                    .map_err(|_| "text drawing failed")?;
                    row += 1;
                    if chars.peek().is_none() {
                        break;
                    }
                }
            }
            present()
        };
        Self {
            device,
            display: Display(Box::new(print)),
            speaker: Speaker(Box::new(beep)),
        }
    }

    pub async fn connect(&self) -> Result<TextSession> {
        Ok(TextSession(self.device.connect().await?))
    }
    pub fn display(&mut self) -> &mut Display<'a> {
        &mut self.display
    }
    pub fn speaker(&mut self) -> &mut Speaker<'a> {
        &mut self.speaker
    }
}

pub struct Display<'a>(Box<dyn FnMut(&str) -> Result<()> + 'a>);
impl Display<'_> {
    /// Replace the screen with wrapped text. The built-in font is ASCII.
    pub fn print(&mut self, message: &str) -> Result<()> {
        (self.0)(message)
    }
}
pub struct Speaker<'a>(Box<dyn FnMut() -> Result<()> + 'a>);
impl Speaker<'_> {
    pub fn beep(&mut self) -> Result<()> {
        (self.0)()
    }
}
pub struct TextSession(Session);
impl TextSession {
    /// Subscribe using a single namespace component.
    pub async fn subscribe(&self, namespace: &str, track: &str) -> Result<TextTrack> {
        Ok(TextTrack(
            self.0
                .subscribe(&[namespace.as_bytes()], track.as_bytes())
                .await?,
        ))
    }

    /// Wait until the underlying relay session disconnects.
    pub async fn wait_disconnected(&self) -> noq::ConnectionError {
        self.0.wait_disconnected().await
    }
}
pub struct TextTrack(Subscription);
impl TextTrack {
    pub async fn next_text(&mut self) -> Result<String> {
        let object = self.0.next_object().await?;
        Ok(std::str::from_utf8(&object.payload)?.to_owned())
    }
}

/// Run a single-threaded application after board initialization.
pub fn run(app: impl std::future::Future<Output = Result<()>>) -> Result<()> {
    let _eventfs = esp_idf_svc::io::vfs::MountedEventfs::mount(1)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(app)
}
