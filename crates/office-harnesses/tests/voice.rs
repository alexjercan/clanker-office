//! Dictation with a fake recorder and a server on the loopback interface.

#![cfg(not(windows))]

mod common;

use std::fs;

use common::{Fakes, LIMIT, assert_ended, until};
use office_core::api::DictationEvent;
use office_core::settings::VoiceSettings;
use office_harnesses::voice::{
    CHUNK_BYTES, Dictation, DictationError, MicrophoneError, TEXT_LIMIT, check, check_microphone,
    recorder_unavailable,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const KEY: &str = "test-transcription-token";
const KEY_ENV: &str = "TEST_TRANSCRIPTION_KEY";

/// What the server does with one request.
#[derive(Clone)]
enum Reply {
    Send(u16, &'static str),
    /// Never answer.
    Hold,
}

enum Seen {
    Request(Vec<u8>),
    Closed,
}

struct Server {
    url: String,
    seen: mpsc::UnboundedReceiver<Seen>,
}

fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).position(|window| window == part)
}

async fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut data = Vec::new();
    loop {
        assert!(stream.read_buf(&mut data).await.unwrap() > 0);
        if let Some(end) = find(&data, b"\r\n\r\n") {
            let header = String::from_utf8(data[..end].to_vec())
                .unwrap()
                .to_lowercase();
            let length: usize = header
                .split("content-length: ")
                .nth(1)
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            while data.len() < end + 4 + length {
                assert!(stream.read_buf(&mut data).await.unwrap() > 0);
            }
            return data;
        }
    }
}

impl Server {
    /// Each request gets the next reply.
    async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/inference", listener.local_addr().unwrap());
        let (sender, seen) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for reply in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = read_request(&mut stream).await;
                sender.send(Seen::Request(request)).unwrap();
                match reply {
                    Reply::Send(status, body) => {
                        let head = format!(
                            "HTTP/1.1 {status} X\r\nLocation: /other\r\nContent-Length: {}",
                            body.len()
                        );
                        let answer = format!("{head}\r\nConnection: close\r\n\r\n{body}");
                        stream.write_all(answer.as_bytes()).await.unwrap();
                    }
                    Reply::Hold => {
                        assert_eq!(stream.read(&mut [0]).await.unwrap_or(0), 0);
                        sender.send(Seen::Closed).unwrap();
                    }
                }
            }
        });
        Self { url, seen }
    }

    fn settings(&self) -> VoiceSettings {
        VoiceSettings {
            url: self.url.clone(),
            model: "test-model".to_owned(),
            key_env: KEY_ENV.to_owned(),
        }
    }

    async fn next(&mut self) -> Seen {
        tokio::time::timeout(LIMIT, self.seen.recv())
            .await
            .unwrap()
            .unwrap()
    }

    /// Check the next request, and return its audio.
    async fn audio(&mut self) -> Vec<u8> {
        let Seen::Request(request) = self.next().await else {
            panic!("the connection closed")
        };
        let has = |part: &str| assert!(find(&request, part.as_bytes()).is_some(), "{part}");
        has("POST /inference HTTP/1.1\r\n");
        has(&format!("authorization: Bearer {KEY}\r\n"));
        has("name=\"response_format\"\r\n\r\njson\r\n");
        has("name=\"model\"\r\n\r\ntest-model\r\n");
        has("name=\"file\"; filename=\"dictation.wav\"\r\nContent-Type: audio/wav\r\n");
        let file = &request[find(&request, b"RIFF").unwrap()..];
        let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        let size = number(40) as usize;
        assert_eq!(number(4) as usize, size + 36);
        assert_eq!(&file[8..24], b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        assert_eq!(
            (number(24), number(28), &file[32..40]),
            (16_000, 32_000, &b"\x02\0\x10\0data"[..])
        );
        file[44..44 + size].to_vec()
    }
}

fn fakes(pcm: &[u8]) -> Fakes {
    let mut fakes = Fakes::empty();
    fakes.install("pw-record", include_str!("fixtures/fake_recorder.py"));
    fakes.environment.set(KEY_ENV, KEY);
    fs::write(fakes.state().join("pcm"), pcm).unwrap();
    fakes
}

fn chunk() -> Vec<u8> {
    let frame = CHUNK_BYTES / 600;
    let loud = b"\x34\x12\xcc\xed".repeat(frame / 4);
    let soft = b"\x34\x0a\xcc\xf5".repeat(frame / 4);
    [loud, soft].concat().repeat(CHUNK_BYTES / (2 * frame))
}

fn start(fakes: &Fakes, server: &Server) -> (Dictation, mpsc::UnboundedReceiver<DictationEvent>) {
    Dictation::start(server.settings(), &fakes.project(), &fakes.environment).unwrap()
}

async fn event(events: &mut mpsc::UnboundedReceiver<DictationEvent>) -> Option<DictationEvent> {
    tokio::time::timeout(LIMIT, events.recv()).await.unwrap()
}

fn text(text: &str) -> Option<DictationEvent> {
    Some(DictationEvent::Text(text.to_owned()))
}

fn error(text: &str) -> Option<DictationEvent> {
    Some(DictationEvent::Error(text.to_owned()))
}

async fn recorder_ended(fakes: &Fakes) {
    assert_ended(&fs::read_to_string(fakes.state().join("pids")).unwrap()).await;
}

#[tokio::test]
async fn speech_becomes_text_in_order() {
    let replies = vec![
        Reply::Send(200, r#"{"text":" hello world "}"#),
        Reply::Send(200, r#"{"text":"again"}"#),
    ];
    let mut server = Server::start(replies).await;
    let tail = &chunk()[..800];
    let mut fakes = fakes(&[&chunk(), tail].concat());
    fakes.environment.set("FAKE_MODE", "tail");
    fs::write(fakes.state().join("tail"), &tail[..400]).unwrap();
    let (dictation, mut events) = start(&fakes, &server);
    assert!(dictation.state().recording && !dictation.state().heard);
    assert_eq!(event(&mut events).await, text("hello world"));
    assert!(dictation.state().heard);
    let written = fakes.state().join("written");
    until(|| written.exists()).await;
    dictation.stop();
    assert_eq!(event(&mut events).await, text("again"));
    assert_eq!(event(&mut events).await, None);
    until(|| !dictation.is_active()).await;
    assert!(!dictation.state().recording && !dictation.state().transcribing);
    assert_eq!(server.audio().await, chunk());
    assert_eq!(
        server.audio().await,
        [tail, &tail[..400]].concat(),
        "the last samples are not lost"
    );
    recorder_ended(&fakes).await;
}

#[tokio::test]
async fn a_service_error_ends_the_dictation() {
    let long = format!(r#"{{"text":"{}"}}"#, "x".repeat(TEXT_LIMIT + 1)).leak();
    for (reply, message) in [
        (
            Reply::Send(503, "{}"),
            "Transcription API returned HTTP 503.",
        ),
        (
            Reply::Send(302, "{}"),
            "Transcription API returned HTTP 302.",
        ),
        (
            Reply::Send(403, KEY),
            "Speech-to-text authentication failed (HTTP 403).",
        ),
        (
            Reply::Send(200, r#"{"wrong":true}"#),
            "Invalid transcription response.",
        ),
        (Reply::Send(200, long), "Invalid transcription response."),
    ] {
        let server = Server::start(vec![reply]).await;
        let fakes = fakes(&chunk());
        let (dictation, mut events) = start(&fakes, &server);
        assert_eq!(event(&mut events).await, error(message));
        assert_eq!(event(&mut events).await, None);
        until(|| !dictation.is_active()).await;
        recorder_ended(&fakes).await;
    }
}

#[tokio::test]
async fn a_cancel_closes_the_request() {
    let mut server = Server::start(vec![Reply::Hold]).await;
    let fakes = fakes(&chunk());
    let (dictation, mut events) = start(&fakes, &server);
    assert_eq!(server.audio().await, chunk());
    assert!(dictation.is_active());
    drop(dictation);
    assert!(matches!(server.next().await, Seen::Closed));
    assert_eq!(event(&mut events).await, None);
    recorder_ended(&fakes).await;
}

#[tokio::test]
async fn a_slow_service_and_a_lost_microphone_are_errors() {
    let server = Server::start(vec![Reply::Hold]).await;
    let slow = fakes(&chunk().repeat(7));
    let (_dictation, mut events) = start(&slow, &server);
    let message = "Transcription cannot keep up with microphone capture.";
    assert_eq!(event(&mut events).await, error(message));

    let mut lost = fakes(&[]);
    lost.environment.set("FAKE_MODE", "missing");
    let (_dictation, mut events) = start(&lost, &server);
    let message = "Microphone capture ended. Check PipeWire and the default input.";
    assert_eq!(event(&mut events).await, error(message));

    let half = fakes(&chunk()[..801]);
    let (dictation, mut events) = start(&half, &server);
    let written = half.state().join("written");
    until(|| written.exists()).await;
    dictation.stop();
    assert_eq!(
        event(&mut events).await,
        error("Microphone capture returned an incomplete sample.")
    );
}

#[tokio::test]
async fn a_dictation_needs_a_recorder_and_a_service() {
    let fakes = fakes(&[]);
    let empty = Fakes::empty();
    let start = |settings: VoiceSettings, fakes: &Fakes| {
        Dictation::start(settings, &fakes.project(), &fakes.environment)
            .err()
            .unwrap()
    };
    let error = start(VoiceSettings::default(), &empty);
    assert_eq!(
        recorder_unavailable(&empty.environment),
        Some(error.clone())
    );
    assert_eq!(
        error.to_string(),
        "Install PipeWire tools and put pw-record on PATH."
    );
    let settings = VoiceSettings {
        url: String::new(),
        ..VoiceSettings::default()
    };
    let missing =
        "Speech-to-text endpoint not configured. Open the clock settings and select Dictation.";
    assert_eq!(start(settings, &fakes).to_string(), missing);
    let settings = VoiceSettings {
        url: "http://127.0.0.1:1/".to_owned(),
        key_env: "NOT_SET".to_owned(),
        ..VoiceSettings::default()
    };
    let error = start(settings, &fakes);
    assert!(matches!(error, DictationError::Settings(_)), "{error}");
}

#[tokio::test]
async fn the_service_check_sends_silence() {
    let replies = vec![
        Reply::Send(200, "{\"text\":\"\"} \r\n"),
        Reply::Send(401, KEY),
        Reply::Send(200, "{\"text\":\"\"}\u{0}trailing"),
    ];
    let mut server = Server::start(replies).await;
    let environment = fakes(&[]).environment;
    assert_eq!(check(server.settings(), &environment).await, Ok(()));
    assert_eq!(server.audio().await, vec![0; 32_000]);
    for message in [
        "Speech-to-text authentication failed (HTTP 401).",
        "Invalid transcription response.",
    ] {
        assert_eq!(
            check(server.settings(), &environment)
                .await
                .unwrap_err()
                .to_string(),
            message
        );
    }
    let closed = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let mut settings = server.settings();
    settings.url = format!("http://{closed}/private?name=value");
    let message = check(settings, &environment).await.unwrap_err().to_string();
    assert_eq!(
        message,
        "Transcription request failed: Connection refused (os error 111)"
    );
}

#[tokio::test]
async fn a_reply_text_obeys_the_limit() {
    let reply = |length| {
        let body = format!(r#"{{"text":"{}"}}"#, "x".repeat(length));
        Reply::Send(200, body.leak())
    };
    let server = Server::start(vec![reply(TEXT_LIMIT), reply(TEXT_LIMIT + 1)]).await;
    let environment = fakes(&[]).environment;
    assert_eq!(check(server.settings(), &environment).await, Ok(()));
    assert_eq!(
        check(server.settings(), &environment)
            .await
            .unwrap_err()
            .to_string(),
        "Invalid transcription response."
    );
}

#[tokio::test]
async fn the_microphone_check_needs_one_sample() {
    let good = fakes(&[0, 0, 0, 0]);
    assert_eq!(
        check_microphone(&good.project(), &good.environment).await,
        Ok(())
    );
    let mut lost = fakes(&[]);
    lost.environment.set("FAKE_MODE", "missing");
    let result = check_microphone(&lost.project(), &lost.environment).await;
    assert_eq!(result, Err(MicrophoneError::NotDetected));
    let empty = Fakes::empty();
    let result = check_microphone(&empty.project(), &empty.environment).await;
    assert_eq!(result, Err(MicrophoneError::NoRecorder));
}
