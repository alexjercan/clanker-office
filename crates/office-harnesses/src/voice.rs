//! Record speech and send it to a speech-to-text service.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use office_core::api::{DictationEvent, DictationState};
use office_core::settings::{VoiceError, VoiceSettings};
use reqwest::{Client, StatusCode, multipart, redirect};
use serde_json::Value;
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, watch};

use crate::environment::Environment;
use crate::launch::Launch;
use crate::process::{ErrorOutput, Process, STOP_GRACE};

/// The name of the recorder in messages.
pub const RECORDER: &str = "PipeWire";
const RECORDER_PROGRAM: &str = "pw-record";
const RECORDER_ARGUMENTS: [&str; 8] = [
    "--raw",
    "--format",
    "s16",
    "--rate",
    "16000",
    "--channels",
    "1",
    "-",
];

const SAMPLE_RATE: u32 = 16_000;
const CHANNELS: u16 = 1;
const SAMPLE_BYTES: u16 = 2;
const SECOND_BYTES: usize = SAMPLE_RATE as usize * CHANNELS as usize * SAMPLE_BYTES as usize;
/// One request has at most three seconds.
pub const CHUNK_BYTES: usize = 3 * SECOND_BYTES;
const BUFFER_BYTES: usize = 5 * CHUNK_BYTES;
const WAV_HEADER_BYTES: u32 = 44;
/// The time to get one sample of the microphone.
const MICROPHONE_TIME: Duration = Duration::from_secs(3);
const REQUEST_TIME: Duration = Duration::from_secs(15);
/// More text for three seconds of speech is not a valid answer.
pub const TEXT_LIMIT: usize = 4096;
/// JSON can need six bytes for one byte of text.
const BODY_LIMIT: usize = TEXT_LIMIT * 6 + 256;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DictationError {
    #[cfg_attr(
        not(windows),
        error("Install PipeWire tools and put {RECORDER_PROGRAM} on PATH.")
    )]
    #[cfg_attr(windows, error("Dictation is not available on Windows."))]
    NoRecorder,
    #[error("{0} Open the clock settings and select Dictation.")]
    Settings(VoiceError),
    #[error("Could not start {RECORDER} recording: {0}")]
    Start(String),
    #[error("Microphone capture ended. Check {RECORDER} and the default input.")]
    CaptureEnded,
    #[error("Microphone capture returned an incomplete sample.")]
    IncompleteSample,
    #[error("Could not read microphone audio.")]
    Read,
    #[error("Transcription cannot keep up with microphone capture.")]
    TooSlow,
    #[error(transparent)]
    Service(#[from] ServiceError),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ServiceError {
    #[error(transparent)]
    Settings(#[from] VoiceError),
    #[error("Could not set up transcription request.")]
    Setup,
    #[error("Transcription request failed: {0}")]
    Request(String),
    #[error("Speech-to-text authentication failed (HTTP {0}).")]
    Authentication(u16),
    #[error("Transcription API returned HTTP {0}.")]
    Status(u16),
    #[error("Invalid transcription response.")]
    Response,
}

/// Why the microphone cannot start.
pub fn recorder_unavailable(environment: &Environment) -> Option<DictationError> {
    recorder(environment)
        .is_none()
        .then_some(DictationError::NoRecorder)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MicrophoneError {
    #[cfg_attr(not(windows), error("Install the recorder to check the microphone."))]
    #[cfg_attr(windows, error("Dictation is not available on Windows."))]
    NoRecorder,
    #[error("Could not start the audio recorder.")]
    Start,
    #[error("Microphone not detected. Check the default audio input.")]
    NotDetected,
}

fn recorder(environment: &Environment) -> Option<Launch> {
    if cfg!(windows) {
        return None;
    }
    Some(Launch {
        program: environment.find_program(RECORDER_PROGRAM)?,
        arguments: RECORDER_ARGUMENTS.iter().map(Into::into).collect(),
        environment: environment.clone(),
    })
}

/// Read one sample and drop it. Also a quiet microphone gives samples.
pub async fn check_microphone(
    folder: &Path,
    environment: &Environment,
) -> Result<(), MicrophoneError> {
    let launch = recorder(environment).ok_or(MicrophoneError::NoRecorder)?;
    let mut process = Process::start(&launch, folder, ErrorOutput::Discard)
        .map_err(|_| MicrophoneError::Start)?;
    let mut output = process.take_output().ok_or(MicrophoneError::Start)?;
    let mut sample = [0; SAMPLE_BYTES as usize];
    match tokio::time::timeout(MICROPHONE_TIME, output.read_exact(&mut sample)).await {
        Ok(Ok(_)) => Ok(()),
        _ => Err(MicrophoneError::NotDetected),
    }
}

fn api_key(
    settings: &VoiceSettings,
    environment: &Environment,
) -> Result<Option<String>, VoiceError> {
    settings.key(|name| environment.get(name)?.to_str().map(str::to_owned))
}

fn wav(pcm: &[u8]) -> Vec<u8> {
    let bytes = pcm.len() as u32; // A chunk is much smaller than 4 GiB.
    let frame = CHANNELS * SAMPLE_BYTES;
    let mut file = Vec::with_capacity(WAV_HEADER_BYTES as usize + pcm.len());
    file.extend(b"RIFF");
    file.extend((bytes + WAV_HEADER_BYTES - 8).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes()); // The size of the format part.
    file.extend(1u16.to_le_bytes()); // Integer PCM.
    file.extend(CHANNELS.to_le_bytes());
    file.extend(SAMPLE_RATE.to_le_bytes());
    file.extend((SAMPLE_RATE * u32::from(frame)).to_le_bytes());
    file.extend(frame.to_le_bytes());
    file.extend((8 * SAMPLE_BYTES).to_le_bytes());
    file.extend(b"data");
    file.extend(bytes.to_le_bytes());
    file.extend(pcm);
    file
}

/// The deepest cause has the useful text. The URL is not in it.
fn cause(error: reqwest::Error) -> ServiceError {
    if error.is_timeout() {
        return ServiceError::Request("Timeout was reached".to_owned());
    }
    let error = error.without_url();
    let mut deepest: &dyn std::error::Error = &error;
    while let Some(source) = deepest.source() {
        deepest = source;
    }
    ServiceError::Request(deepest.to_string())
}

/// Text of at most three seconds of speech.
async fn transcribe(
    settings: VoiceSettings,
    key: Option<String>,
    pcm: Vec<u8>,
) -> Result<String, ServiceError> {
    // Without redirects, the key goes only to the configured service.
    let client = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(REQUEST_TIME)
        .build()
        .map_err(|_| ServiceError::Setup)?;
    let file = multipart::Part::bytes(wav(&pcm))
        .file_name("dictation.wav")
        .mime_str("audio/wav")
        .map_err(|_| ServiceError::Setup)?;
    let mut form = multipart::Form::new()
        .part("file", file)
        .text("response_format", "json");
    if !settings.model.is_empty() {
        form = form.text("model", settings.model);
    }
    let mut request = client.post(settings.url).multipart(form);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let mut response = request.send().await.map_err(cause)?;
    match response.status() {
        StatusCode::OK => {}
        status @ (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            return Err(ServiceError::Authentication(status.as_u16()));
        }
        status => return Err(ServiceError::Status(status.as_u16())),
    }
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(cause)? {
        body.extend(part);
        if body.len() > BODY_LIMIT {
            return Err(ServiceError::Response);
        }
    }
    let reply: Value = serde_json::from_slice(&body).map_err(|_| ServiceError::Response)?;
    let text = reply
        .get("text")
        .and_then(Value::as_str)
        .ok_or(ServiceError::Response)?;
    if text.len() > TEXT_LIMIT || text.contains('\0') {
        return Err(ServiceError::Response);
    }
    Ok(text.to_owned())
}

/// Send one second of silence. A useful answer is not necessary, but it must be valid.
pub async fn check(settings: VoiceSettings, environment: &Environment) -> Result<(), ServiceError> {
    let key = api_key(&settings, environment)?;
    transcribe(settings, key, vec![0; SECOND_BYTES])
        .await
        .map(drop)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Record,
    Stop,
}

/// A recording in work. Drop it to cancel: that drops the audio and closes the request.
#[derive(Debug)]
pub struct Dictation {
    control: watch::Sender<Control>,
    state: watch::Receiver<DictationState>,
    task: tokio::task::JoinHandle<()>,
}

type Request = Pin<Box<dyn Future<Output = Result<String, ServiceError>> + Send>>;

struct Recording {
    settings: VoiceSettings,
    key: Option<String>,
    process: Process,
    state: watch::Sender<DictationState>,
    events: mpsc::UnboundedSender<DictationEvent>,
}

impl Dictation {
    /// Start the microphone. The channel gives the text in order, and it closes after the last text.
    pub fn start(
        settings: VoiceSettings,
        folder: &Path,
        environment: &Environment,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DictationEvent>), DictationError> {
        let launch = recorder(environment).ok_or(DictationError::NoRecorder)?;
        let key = api_key(&settings, environment).map_err(DictationError::Settings)?;
        let mut process = Process::start(&launch, folder, ErrorOutput::Inherit)
            .map_err(|error| DictationError::Start(error.to_string()))?;
        drop(process.take_input());
        let (control, commands) = watch::channel(Control::Record);
        let (state_sender, state) = watch::channel(DictationState {
            recording: true,
            ..DictationState::default()
        });
        let (events, receiver) = mpsc::unbounded_channel();
        let recording = Recording {
            settings,
            key,
            process,
            state: state_sender,
            events,
        };
        let task = tokio::spawn(recording.run(commands));
        Ok((
            Self {
                control,
                state,
                task,
            },
            receiver,
        ))
    }

    /// End the recording, and send the rest of the audio.
    pub fn stop(&self) {
        // The task can be at its end already.
        let _ = self.control.send(Control::Stop);
    }

    pub fn state(&self) -> DictationState {
        *self.state.borrow()
    }

    /// Does the recording or its last request still work?
    pub fn is_active(&self) -> bool {
        !self.task.is_finished()
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Recording {
    async fn run(mut self, commands: watch::Receiver<Control>) {
        let result = self.work(commands).await;
        self.state.send_modify(|state| {
            state.recording = false;
            state.transcribing = false;
        });
        if let Err(error) = result {
            // Without a receiver, nobody needs the text.
            let _ = self.events.send(DictationEvent::Error(error.to_string()));
        }
    }

    fn received(&self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.state.send_modify(|state| state.heard = true);
            let _ = self.events.send(DictationEvent::Text(text.to_owned()));
        }
    }

    async fn work(&mut self, mut commands: watch::Receiver<Control>) -> Result<(), DictationError> {
        let mut output = self.process.take_output().ok_or(DictationError::Read)?;
        let mut audio = Vec::with_capacity(BUFFER_BYTES);
        let mut part = vec![0; CHUNK_BYTES];
        let mut request: Option<Request> = None;
        let mut recording = true;
        let mut capturing = true;
        let kill = tokio::time::sleep(Duration::MAX);
        tokio::pin!(kill);
        loop {
            if request.is_none()
                && (audio.len() >= CHUNK_BYTES || (!capturing && !audio.is_empty()))
            {
                let rest = audio.split_off(audio.len().min(CHUNK_BYTES));
                let chunk = std::mem::replace(&mut audio, rest);
                request = Some(Box::pin(transcribe(
                    self.settings.clone(),
                    self.key.clone(),
                    chunk,
                )));
            }
            if !capturing && request.is_none() {
                return Ok(());
            }
            if audio.len() >= BUFFER_BYTES {
                return Err(DictationError::TooSlow);
            }
            tokio::select! {
                count = output.read(&mut part), if capturing => match count {
                    Ok(0) if recording => return Err(DictationError::CaptureEnded),
                    Ok(0) if !audio.len().is_multiple_of(SAMPLE_BYTES.into()) => {
                        return Err(DictationError::IncompleteSample);
                    }
                    Ok(0) => capturing = false,
                    Ok(count) => audio.extend_from_slice(&part[..count]),
                    Err(_) => return Err(DictationError::Read),
                },
                reply = async { request.as_mut().expect("a request is open").await }, if request.is_some() => {
                    request = None;
                    self.received(&reply?);
                }
                _ = commands.changed(), if recording => {
                    recording = false;
                    self.state.send_modify(|state| {
                        state.recording = false;
                        state.transcribing = true;
                    });
                    // The recorder writes its last samples and ends.
                    self.process.request_stop();
                    kill.as_mut().reset(tokio::time::Instant::now() + STOP_GRACE);
                }
                () = &mut kill, if capturing && !recording => {
                    self.process.request_kill();
                    kill.as_mut().reset(tokio::time::Instant::now() + STOP_GRACE);
                }
            }
        }
    }
}
