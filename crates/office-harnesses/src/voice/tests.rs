//! The recorder thread with a device that is not real. These tests run on each system.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use office_core::api::DictationEvent;
use office_core::settings::VoiceSettings;
use tokio::sync::mpsc;

use super::device::{BUFFER_BYTES, BUFFERS, Device, DeviceError, Recorder};
use super::{CHUNK_BYTES, Dictation, DictationError, RECORDER, Source};

const LIMIT: Duration = Duration::from_secs(20);
const TAIL: &[u8] = b"ef";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    OpenFails(DeviceError),
    OpenHangs,
    AddFails,
    CloseFails,
    CloseHangs,
}

/// The state of the device that a test can see.
#[derive(Default)]
struct Board {
    fault: Fault,
    is_open: bool,
    is_running: bool,
    closes: usize,
    queue: Vec<usize>,
    done: [Option<Vec<u8>>; BUFFERS],
    prepared: [bool; BUFFERS],
}

impl Board {
    fn complete(&mut self, samples: &[u8]) {
        assert!(samples.len() <= BUFFER_BYTES);
        let buffer = self.queue.remove(0);
        self.done[buffer] = Some(samples.to_vec());
    }
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Board>>);

fn hang() -> ! {
    loop {
        std::thread::park();
    }
}

impl Fake {
    fn new(fault: Fault) -> Self {
        let fake = Self::default();
        fake.board().fault = fault;
        fake
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        self.0.lock().unwrap()
    }

    fn recorder(&self) -> Recorder {
        let fake = self.clone();
        let open = move || {
            let fault = fake.board().fault;
            match fault {
                Fault::OpenFails(error) => return Err(error),
                Fault::OpenHangs => hang(),
                _ => {}
            }
            fake.board().is_open = true;
            Ok(fake)
        };
        Recorder::start(open).unwrap()
    }

    /// Give samples to the program when the driver has a buffer.
    async fn speak(&self, samples: &[u8]) {
        for part in samples.chunks(BUFFER_BYTES) {
            until(|| self.board().is_running && !self.board().queue.is_empty()).await;
            self.board().complete(part);
        }
    }
}

impl Device for Fake {
    fn prepare(&mut self, buffer: usize) -> Result<(), DeviceError> {
        self.board().prepared[buffer] = true;
        Ok(())
    }

    fn add(&mut self, buffer: usize) -> Result<(), DeviceError> {
        let mut board = self.board();
        assert!(board.prepared[buffer] && !board.queue.contains(&buffer));
        if board.fault == Fault::AddFails && buffer == 3 {
            return Err(DeviceError::Memory);
        }
        board.done[buffer] = None;
        board.queue.push(buffer);
        Ok(())
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        let mut board = self.board();
        assert_eq!(board.queue.len(), BUFFERS);
        board.is_running = true;
        Ok(())
    }

    fn done(&self, buffer: usize) -> Option<Vec<u8>> {
        self.board().done[buffer].clone()
    }

    fn stop(&mut self) {
        let mut board = self.board();
        if !board.queue.is_empty() {
            board.complete(TAIL);
        }
    }

    fn reset(&mut self) -> Result<(), DeviceError> {
        let mut board = self.board();
        while !board.queue.is_empty() {
            board.complete(&[]);
        }
        board.is_running = false;
        Ok(())
    }

    fn unprepare(&mut self, buffer: usize) {
        let mut board = self.board();
        assert!(!board.queue.contains(&buffer) && !board.is_running);
        assert!(std::mem::take(&mut board.prepared[buffer]));
    }

    fn close(self) -> Result<(), DeviceError> {
        let fault = self.board().fault;
        match fault {
            Fault::CloseFails => return Err(DeviceError::Other(33)),
            Fault::CloseHangs => hang(),
            _ => {}
        }
        let mut board = self.board();
        assert!(board.is_open && !board.is_running && board.queue.is_empty());
        assert_eq!(board.prepared, [false; BUFFERS]);
        board.is_open = false;
        board.closes += 1;
        Ok(())
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn event(events: &mut mpsc::UnboundedReceiver<DictationEvent>) -> Option<DictationEvent> {
    tokio::time::timeout(LIMIT, events.recv()).await.unwrap()
}

fn error(text: &str) -> Option<DictationEvent> {
    Some(DictationEvent::Error(text.to_owned()))
}

/// A speech service. It answers with the number of samples and the last byte.
fn service() -> VoiceSettings {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut data = Vec::new();
            let mut part = [0; 4096];
            // The last boundary of the form ends with this.
            while !data.ends_with(b"--\r\n") {
                let count = stream.read(&mut part).unwrap();
                data.extend_from_slice(&part[..count]);
            }
            let find = |text: &[u8]| data.windows(text.len()).position(|part| part == text);
            let at = find(b"\x10\0data").unwrap() + 6;
            let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
            let last = char::from(data[at + 3 + size]);
            let body = format!(r#"{{"text":"{size} {last}"}}"#);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", body.len());
            write!(stream, "{head}\r\nConnection: close\r\n\r\n{body}").unwrap();
        }
    });
    VoiceSettings {
        url,
        ..VoiceSettings::default()
    }
}

fn dictation(fake: &Fake) -> (Dictation, mpsc::UnboundedReceiver<DictationEvent>) {
    Dictation::record(fake.recorder(), service(), None)
}

#[tokio::test]
async fn a_stop_gives_the_last_samples_and_closes_the_device() {
    let fake = Fake::default();
    let mut recorder = fake.recorder();
    let mut audio = Vec::new();
    // More parts than buffers: the driver gets its buffers again.
    let speech: Vec<u8> = (0..20 * BUFFER_BYTES).map(|at| at as u8).collect();
    let speak = fake.speak(&speech);
    let read = async {
        while audio.len() < speech.len() {
            assert!(recorder.read(&mut audio).await.unwrap() > 0);
        }
    };
    tokio::join!(speak, read);
    recorder.stop();
    while recorder.read(&mut audio).await.unwrap() > 0 {}
    recorder.close().await.unwrap();
    assert!(audio == [&speech, TAIL].concat());
    assert!(!fake.board().is_open);
    assert_eq!(fake.board().closes, 1);
}

#[tokio::test]
async fn a_dictation_sends_all_samples_of_the_device() {
    let fake = Fake::default();
    let (dictation, mut events) = dictation(&fake);
    fake.speak(&vec![b'x'; CHUNK_BYTES]).await;
    let text = |text: &str| Some(DictationEvent::Text(text.to_owned()));
    assert_eq!(event(&mut events).await, text("96000 x"));
    dictation.stop();
    assert_eq!(event(&mut events).await, text("2 f"));
    assert_eq!(event(&mut events).await, None);
    assert!(!fake.board().is_open);
}

#[tokio::test]
async fn a_cancel_drops_the_samples_and_closes_the_device() {
    let fake = Fake::default();
    let (dictation, mut events) = dictation(&fake);
    fake.speak(b"abcd").await;
    drop(dictation);
    assert_eq!(event(&mut events).await, None);
    until(|| fake.board().closes == 1).await;
}

#[tokio::test]
async fn an_open_error_tells_its_cause() {
    for cause in [
        DeviceError::Missing,
        DeviceError::Busy,
        DeviceError::Format,
        DeviceError::Refused,
    ] {
        let (_dictation, mut events) = dictation(&Fake::new(Fault::OpenFails(cause)));
        let message = format!("Could not start {RECORDER} recording: {cause}");
        assert_eq!(event(&mut events).await, error(&message));
        assert_eq!(event(&mut events).await, None);
    }
    // The device is open already when this one fails. Only four buffers are prepared.
    let fake = Fake::new(Fault::AddFails);
    let mut recorder = fake.recorder();
    let result = recorder.read(&mut Vec::new()).await;
    assert_eq!(result, Err(DictationError::Device(DeviceError::Memory)));
    until(|| fake.board().closes == 1).await;
}

#[tokio::test]
async fn a_device_that_hangs_gives_an_error() {
    let open = async {
        let fake = Fake::new(Fault::OpenHangs);
        let (dictation, mut events) = dictation(&fake);
        let message = format!("{RECORDER} does not answer. Check the default input.");
        assert_eq!(event(&mut events).await, error(&message));
        until(|| !dictation.is_active()).await;
    };
    let silent = async {
        let fake = Fake::default();
        let mut recorder = fake.recorder();
        let result = recorder.read(&mut Vec::new()).await;
        assert_eq!(result, Err(DictationError::NoAnswer));
    };
    let close = async {
        for fault in [Fault::CloseFails, Fault::CloseHangs] {
            let (dictation, mut events) = dictation(&Fake::new(fault));
            tokio::time::sleep(Duration::from_millis(50)).await;
            dictation.stop();
            // The text is not lost.
            let text = Some(DictationEvent::Text("2 f".to_owned()));
            assert_eq!(event(&mut events).await, text, "{fault:?}");
            let message = format!("{RECORDER} did not close the microphone.");
            assert_eq!(event(&mut events).await, error(&message), "{fault:?}");
        }
    };
    tokio::join!(open, silent, close);
}

#[tokio::test]
async fn a_cancel_does_not_wait_for_a_device_that_hangs() {
    for fault in [Fault::OpenHangs, Fault::CloseHangs] {
        let (dictation, mut events) = dictation(&Fake::new(fault));
        let start = Instant::now();
        drop(dictation);
        assert_eq!(event(&mut events).await, None);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
