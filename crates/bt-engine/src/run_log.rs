//! The CLI runs one test per process. Its workers share one compressed diagnostic stream.
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Mutex;

pub const FILE: &str = bt_sink::RUN_LOG_FILE;
struct Writer {
    encoder: zstd::Encoder<'static, File>,
    error: Option<io::Error>,
}
static WRITER: Mutex<Option<Writer>> = Mutex::new(None);

pub fn active() -> bool {
    WRITER.lock().unwrap().is_some()
}

pub struct Capture {
    open: bool,
}
impl Capture {
    pub fn start(dir: &Path) -> io::Result<Self> {
        let mut writer = WRITER.lock().unwrap();
        if writer.is_some() {
            return Err(io::Error::other("A run log is already open"));
        }
        let mut encoder = zstd::Encoder::new(File::create_new(dir.join(FILE))?, 1)?;
        encoder.include_checksum(true)?;
        *writer = Some(Writer {
            encoder,
            error: None,
        });
        Ok(Self { open: true })
    }
    pub fn finish(mut self) -> io::Result<()> {
        self.open = false;
        let Some(writer) = WRITER.lock().unwrap().take() else {
            return Ok(());
        };
        writer.encoder.finish()?.sync_all()?;
        writer.error.map_or(Ok(()), Err)
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        if self.open
            && let Some(writer) = WRITER.lock().unwrap().take()
        {
            let _ = writer.encoder.finish();
        }
    }
}
pub fn record(message: std::fmt::Arguments<'_>) {
    if let Some(writer) = WRITER.lock().unwrap().as_mut()
        && writer.error.is_none()
        && let Err(e) = writeln!(
            writer.encoder,
            "{} {}",
            chrono::Local::now().format("%H:%M:%S%.3f"),
            message
        )
    {
        writer.error = Some(e);
    }
}

/// A log line of the run: saved, printed and passed on to followers.
pub(crate) fn stderr(message: std::fmt::Arguments<'_>) {
    record(message);
    bt_live::log(message);
}
