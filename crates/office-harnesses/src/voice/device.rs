//! The microphone on Windows: a sound device that writes into our buffers.
//!
//! A driver can block in each call. Thus the device has its own thread, and nobody waits for that
//! thread without a limit. The calls of the device are behind a trait, so that the tests can use a
//! device that is not real.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{DictationError, SECOND_BYTES, Source};

pub(super) const BUFFERS: usize = 8;
const BUFFER_MILLISECONDS: usize = 100;
pub(super) const BUFFER_BYTES: usize = SECOND_BYTES * BUFFER_MILLISECONDS / 1000;
/// The time between two looks at the buffers.
const POLL: Duration = Duration::from_millis(20);
/// A device that is silent for this time does not work. A quiet microphone gives samples too. A wireless one can need
/// some seconds to open.
const DEVICE_LIMIT: Duration = Duration::from_secs(5);
const THREAD_NAME: &str = "microphone";

/// Why the device does not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DeviceError {
    #[error("There is no microphone. Connect one, and check the default input.")]
    Missing,
    #[error("Another program uses the microphone.")]
    Busy,
    #[error("The microphone cannot record 16 kHz mono sound.")]
    Format,
    #[error(
        "Windows did not open the microphone. Let desktop apps use it in the Windows privacy settings."
    )]
    Refused,
    #[error("There is not enough memory.")]
    Memory,
    #[error("Windows audio error {0}.")]
    Other(u32),
}

/// The calls of an open input device with [`BUFFERS`] buffers of [`BUFFER_BYTES`] bytes.
pub(super) trait Device {
    fn prepare(&mut self, buffer: usize) -> Result<(), DeviceError>;
    /// Give the buffer to the driver.
    fn add(&mut self, buffer: usize) -> Result<(), DeviceError>;
    fn start(&mut self) -> Result<(), DeviceError>;
    /// The samples of a buffer that the driver gave back.
    fn done(&self, buffer: usize) -> Option<Vec<u8>>;
    /// Stop after the current buffer.
    fn stop(&mut self);
    /// The driver gives back all buffers.
    fn reset(&mut self) -> Result<(), DeviceError>;
    fn unprepare(&mut self, buffer: usize);
    /// After an error, the driver can still use the buffers. Then they must stay in memory.
    fn close(self) -> Result<(), DeviceError>;
}

/// An open device that records. The driver fills the buffers in a circle.
struct Capture<D: Device> {
    device: D,
    prepared: usize,
    next: usize,
}

impl<D: Device> Capture<D> {
    fn start(device: D) -> Result<Self, DeviceError> {
        let mut capture = Self {
            device,
            prepared: 0,
            next: 0,
        };
        match capture.fill() {
            Ok(()) => Ok(capture),
            Err(error) => {
                // The first error tells the cause.
                let _ = capture.close();
                Err(error)
            }
        }
    }

    fn fill(&mut self) -> Result<(), DeviceError> {
        for buffer in 0..BUFFERS {
            self.device.prepare(buffer)?;
            self.prepared += 1;
            self.device.add(buffer)?;
        }
        self.device.start()
    }

    fn take(&mut self) -> Option<Vec<u8>> {
        let samples = self.device.done(self.next)?;
        self.next = (self.next + 1) % BUFFERS;
        Some(samples)
    }

    /// The samples of all full buffers. The driver gets the buffers again.
    fn read(&mut self) -> Result<Vec<u8>, DeviceError> {
        let mut audio = Vec::new();
        for _ in 0..BUFFERS {
            let buffer = self.next;
            let Some(samples) = self.take() else { break };
            audio.extend(samples);
            self.device.add(buffer)?;
        }
        Ok(audio)
    }

    /// Stop the device and return the samples that are left.
    fn finish(&mut self) -> Result<Vec<u8>, DeviceError> {
        self.device.stop();
        self.device.reset()?;
        Ok((0..BUFFERS).map_while(|_| self.take()).flatten().collect())
    }

    fn close(mut self) -> Result<(), DeviceError> {
        // If this fails, the close fails too.
        let _ = self.device.reset();
        for buffer in 0..self.prepared {
            self.device.unprepare(buffer);
        }
        self.device.close()
    }
}

/// What the thread of the device tells. The end of the channel is the end of the thread.
enum Report {
    Samples(Vec<u8>),
    /// There are no more samples after a stop.
    End,
    Failed(DictationError),
}

struct Stop;

/// The work of the thread. Without a listener, the recording is cancelled.
fn record<D: Device>(
    open: impl FnOnce() -> Result<D, DeviceError>,
    commands: &Receiver<Stop>,
    reports: &mpsc::UnboundedSender<Report>,
) {
    let mut capture = match open().and_then(Capture::start) {
        Ok(capture) => capture,
        Err(error) => {
            let _ = reports.send(Report::Failed(DictationError::Device(error)));
            return;
        }
    };
    let last = loop {
        match commands.recv_timeout(POLL) {
            Err(RecvTimeoutError::Timeout) => match capture.read() {
                Ok(audio) if audio.is_empty() => {}
                Ok(audio) => {
                    let _ = reports.send(Report::Samples(audio));
                }
                Err(_) => break Report::Failed(DictationError::Read),
            },
            Ok(Stop) => match capture.finish() {
                Ok(audio) => {
                    let _ = reports.send(Report::Samples(audio));
                    break Report::End;
                }
                Err(_) => break Report::Failed(DictationError::Read),
            },
            Err(RecvTimeoutError::Disconnected) => break Report::End,
        }
    };
    // The text of the last samples does not wait for the close.
    let _ = reports.send(last);
    if capture.close().is_err() && reports.send(Report::Failed(DictationError::Close)).is_err() {
        eprintln!("office: {}", DictationError::Close);
    }
}

/// The samples of a device. Drop it to cancel. That does not wait for the device.
pub(super) struct Recorder {
    commands: Sender<Stop>,
    reports: mpsc::UnboundedReceiver<Report>,
    /// The device must answer before this time.
    limit: Instant,
}

impl Recorder {
    pub fn start<D: Device>(
        open: impl FnOnce() -> Result<D, DeviceError> + Send + 'static,
    ) -> Result<Self, DictationError> {
        let (commands, receiver) = channel();
        let (sender, reports) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || record(open, &receiver, &sender))
            .map_err(|error| DictationError::Start(error.to_string()))?;
        Ok(Self {
            commands,
            reports,
            limit: Instant::now() + DEVICE_LIMIT,
        })
    }

    async fn report(&mut self) -> Result<Option<Report>, DictationError> {
        let report = tokio::time::timeout_at(self.limit, self.reports.recv())
            .await
            .map_err(|_| DictationError::NoAnswer)?;
        self.limit = Instant::now() + DEVICE_LIMIT;
        Ok(report)
    }
}

impl Source for Recorder {
    async fn read(&mut self, audio: &mut Vec<u8>) -> Result<usize, DictationError> {
        loop {
            match self.report().await? {
                Some(Report::Samples(samples)) if samples.is_empty() => {}
                Some(Report::Samples(samples)) => {
                    audio.extend_from_slice(&samples);
                    return Ok(samples.len());
                }
                Some(Report::Failed(error)) => return Err(error),
                Some(Report::End) | None => return Ok(0),
            }
        }
    }

    fn stop(&mut self) {
        // A thread that ended has told the reason.
        let _ = self.commands.send(Stop);
        self.limit = Instant::now() + DEVICE_LIMIT;
    }

    async fn close(&mut self) -> Result<(), DictationError> {
        self.limit = Instant::now() + DEVICE_LIMIT;
        match self.report().await {
            Ok(Some(Report::Failed(error))) => Err(error),
            Ok(_) => Ok(()),
            Err(_) => Err(DictationError::Close),
        }
    }
}
