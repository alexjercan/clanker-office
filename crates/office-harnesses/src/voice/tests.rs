//! The recorder thread with a device that is not real. These tests run on each system.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use office_core::api::DictationEvent;
use office_core::settings::VoiceSettings;
use tokio::sync::mpsc;

use super::device::{BUFFER_BYTES, BUFFERS, Device, DeviceError, Recorder};
use super::{
    CHUNK_BYTES, Chunker, Dictation, DictationError, FLUSH_FRAMES, FRAME_BYTES, MARGIN_FRAMES,
    MAX_FRAMES, MIN_FLUSH_BYTES, PAUSE_FRAMES, RECORDER, SHORT_PAUSE_FRAMES, Source,
};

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
    let speech = [vec![b'x'; FRAME_BYTES], vec![b'X'; FRAME_BYTES]]
        .concat()
        .repeat(MAX_FRAMES / 2);
    fake.speak(&speech).await;
    let text = |text: &str| Some(DictationEvent::Text(text.to_owned()));
    assert_eq!(event(&mut events).await, text(&format!("{CHUNK_BYTES} X")));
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

/// A fixed-amplitude PCM signal with a zero mean, measured in 20 ms frames.
fn pcm(frames: usize, amplitude: i16) -> Vec<u8> {
    let a = amplitude.to_le_bytes();
    let b = (-amplitude).to_le_bytes();
    [a, b].concat().repeat(frames * FRAME_BYTES / 4)
}

#[test]
fn a_pause_keeps_the_edges_of_both_phrases() {
    let mut chunker = Chunker::default();
    let first = pcm(90, 3000);
    // A brief quiet sound inside a phrase does not split it.
    let gap = pcm(6, 30);
    let more = pcm(20, 2500);
    let pause = pcm(24, 0);
    let second = pcm(80, 4500);
    let input = [&first, &gap, &more, &pause, &second]
        .into_iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    let mut audio = Vec::new();
    let mut chunks = Vec::new();
    // Device reads can end in the middle of a frame or of a sample.
    for part in input.chunks(911) {
        audio.extend(part);
        while let Some(chunk) = chunker.next(&mut audio) {
            chunks.push(chunk);
        }
    }
    assert_eq!(chunks, [[first, gap, more, pcm(5, 0)].concat()]);
    assert_eq!(
        chunker.flush(&mut audio).unwrap(),
        [pcm(5, 0), second].concat()
    );
}

#[test]
fn steady_hum_is_not_speech() {
    let mut chunker = Chunker::default();
    let mut audio = pcm(MAX_FRAMES, 260);
    assert!(chunker.next(&mut audio).is_none());
    assert_eq!(audio, pcm(FLUSH_FRAMES, 260));
    let phrase = pcm(90, 2500);
    audio.extend(&phrase);
    audio.extend(pcm(22, 300));
    assert_eq!(
        chunker.next(&mut audio).unwrap(),
        [pcm(5, 260), phrase, pcm(5, 300)].concat()
    );
    assert!(chunker.next(&mut audio).is_none());
    assert!(chunker.flush(&mut audio).is_none());
}

#[test]
fn continuous_speech_cuts_at_a_quiet_valley_and_keeps_the_tail() {
    let mut chunker = Chunker::default();
    let speech = [pcm(5, 4000), pcm(5, 5000)].concat().repeat(53);
    let mut audio = [speech, pcm(5, 250), pcm(MAX_FRAMES - 535, 3500)].concat();
    let original = audio.clone();
    let chunk = chunker.next(&mut audio).unwrap();
    assert_eq!(chunk.len(), 535 * FRAME_BYTES);
    assert!(chunker.next(&mut audio).is_none());
    assert_eq!(
        [chunk, chunker.flush(&mut audio).unwrap()].concat(),
        original
    );
}

#[test]
fn only_silence_stays_bounded_without_requests() {
    let mut chunker = Chunker::default();
    let mut audio = Vec::new();
    let silence = pcm(MAX_FRAMES, 0);
    for _ in 0..8 {
        audio.extend(&silence);
        assert!(chunker.next(&mut audio).is_none());
        assert_eq!(audio.len(), FLUSH_FRAMES * FRAME_BYTES);
    }
    assert!(chunker.flush(&mut audio).is_none());
}

#[test]
fn quiet_speech_survives_startup_and_room_hum() {
    for (room, speech) in [(0, 300), (300, 700), (100, 300)] {
        let mut chunker = Chunker::default();
        let mut audio = Vec::new();
        let phrase = pcm(250, speech);
        let lead = if room == 0 { Vec::new() } else { pcm(50, room) };
        let input = [lead, phrase.clone(), pcm(PAUSE_FRAMES, room)].concat();
        let mut sent = None;
        for frame in input.chunks(FRAME_BYTES) {
            audio.extend(frame);
            if let Some(chunk) = chunker.next(&mut audio) {
                assert!(sent.replace(chunk).is_none());
            }
        }
        let sent = sent.unwrap();
        let trailing = MARGIN_FRAMES * FRAME_BYTES;
        assert!(
            sent[..sent.len() - trailing].ends_with(&phrase),
            "room RMS {room}"
        );
    }
}

#[test]
fn a_softer_continuation_keeps_all_the_speech() {
    for rms in [1200, 900, 600] {
        let mut chunker = Chunker::default();
        let mut audio = pcm(50, 30);
        assert!(chunker.next(&mut audio).is_none());
        let loud = pcm(100, 3000);
        let soft = pcm(150, rms);
        let mut sent = Vec::new();
        for frame in [&loud[..], &soft[..]].concat().chunks(FRAME_BYTES) {
            audio.extend(frame);
            while let Some(chunk) = chunker.next(&mut audio) {
                sent.extend(chunk);
            }
        }
        sent.extend(chunker.flush(&mut audio).unwrap());
        let expected = [pcm(MARGIN_FRAMES, 30), loud, soft].concat();
        assert!(
            sent == expected,
            "PCM changed at soft RMS {rms}: {} bytes sent, expected {}",
            sent.len(),
            expected.len()
        );
    }
}

#[test]
fn stop_sends_audio_below_the_gate_when_at_least_a_quarter_second_remains() {
    for (bytes, send) in [
        (MIN_FLUSH_BYTES - 2, false),
        (MIN_FLUSH_BYTES, true),
        (30 * FRAME_BYTES, true),
    ] {
        let mut chunker = Chunker::default();
        let mut audio = pcm(FLUSH_FRAMES, 8);
        audio.truncate(bytes);
        let expected = send.then(|| audio.clone());
        assert!(chunker.next(&mut audio).is_none());
        assert_eq!(chunker.voiced, 0);
        assert_eq!(chunker.flush(&mut audio), expected);
    }
}

#[test]
fn a_steady_louder_background_becomes_the_noise_floor() {
    for (first, room) in [(0, 80), (0, 120), (0, 500), (30, 200)] {
        let mut chunker = Chunker::default();
        let mut audio = Vec::new();
        let input = [pcm(3, first), pcm(2 * MAX_FRAMES, room)].concat();
        for frame in input.chunks(FRAME_BYTES) {
            audio.extend(frame);
            assert!(chunker.next(&mut audio).is_none(), "room RMS {room}");
        }
        for _ in 0..4 {
            let speech = pcm(125, 1600);
            audio.extend(&speech);
            audio.extend(pcm(40, room));
            let chunk = chunker.next(&mut audio).unwrap();
            assert_eq!(
                chunk,
                [pcm(MARGIN_FRAMES, room), speech, pcm(MARGIN_FRAMES, room)].concat()
            );
            assert!(chunker.next(&mut audio).is_none());
        }
    }
}

#[test]
fn a_short_phrase_is_sent_after_one_second_of_quiet() {
    let mut chunker = Chunker::default();
    let phrase = pcm(30, 900);
    let mut audio = [phrase.clone(), pcm(SHORT_PAUSE_FRAMES - 1, 0)].concat();
    assert!(chunker.next(&mut audio).is_none());
    audio.extend(pcm(1, 0));
    assert_eq!(
        chunker.next(&mut audio).unwrap(),
        [phrase, pcm(MARGIN_FRAMES, 0)].concat()
    );
}

struct Burst(Option<Vec<u8>>);

impl Source for Burst {
    async fn read(&mut self, audio: &mut Vec<u8>) -> Result<usize, DictationError> {
        let Some(samples) = self.0.take() else {
            return std::future::pending().await;
        };
        let count = samples.len();
        audio.extend(samples);
        Ok(count)
    }

    fn stop(&mut self) {}

    async fn close(&mut self) -> Result<(), DictationError> {
        Ok(())
    }
}

#[tokio::test]
async fn speech_queued_past_the_buffer_reports_backpressure() {
    // At most one request can start, and another four chunks would wait.
    let speech = [pcm(5, 4000), pcm(5, 5000)]
        .concat()
        .repeat(5 * MAX_FRAMES / 10);
    let source = Burst(Some(speech));
    let (_dictation, mut events) = Dictation::record(source, VoiceSettings::default(), None);
    assert_eq!(
        event(&mut events).await,
        error(&DictationError::TooSlow.to_string())
    );
    assert_eq!(event(&mut events).await, None);
}
