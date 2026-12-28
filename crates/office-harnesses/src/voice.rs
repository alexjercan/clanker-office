//! Record speech and send it to a speech-to-text service.

use std::collections::VecDeque;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use office_core::api::{DictationEvent, DictationState};
use office_core::settings::{VoiceError, VoiceSettings};
use reqwest::{Client, StatusCode, multipart, redirect};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::{mpsc, watch};

use crate::environment::Environment;
use crate::process::ErrorOutput;

#[cfg(any(windows, test))]
mod device;
#[cfg(not(windows))]
mod program;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod wave_in;

#[cfg(not(windows))]
use program as platform;
#[cfg(windows)]
use wave_in as platform;

#[cfg(windows)]
pub use device::DeviceError;
pub use platform::{RECORDER, recorder_unavailable};

const SAMPLE_RATE: u32 = 16_000;
const CHANNELS: u16 = 1;
const SAMPLE_BYTES: u16 = 2;
const SECOND_BYTES: usize = SAMPLE_RATE as usize * CHANNELS as usize * SAMPLE_BYTES as usize;
/// A request contains at most twelve seconds of PCM.
pub const CHUNK_BYTES: usize = 12 * SECOND_BYTES;
const BUFFER_BYTES: usize = 4 * CHUNK_BYTES;
const FRAME_BYTES: usize = SECOND_BYTES / 50;
const MARGIN_FRAMES: usize = 5;
const PAUSE_FRAMES: usize = 20;
const SHORT_PAUSE_FRAMES: usize = 50;
const SPEECH_FRAMES: usize = 75;
const STEADY_FRAMES: usize = 300;
const MIN_FLUSH_BYTES: usize = SECOND_BYTES / 4;
const FLUSH_FRAMES: usize = SHORT_PAUSE_FRAMES;
const MAX_FRAMES: usize = CHUNK_BYTES / FRAME_BYTES;
const WAV_HEADER_BYTES: u32 = 44;
/// The time to get one sample of the microphone.
const MICROPHONE_TIME: Duration = Duration::from_secs(3);
const REQUEST_TIME: Duration = Duration::from_secs(45);
/// Maximum text from twelve seconds of speech.
pub const TEXT_LIMIT: usize = 16_384;
/// JSON can need six bytes for one byte of text.
const BODY_LIMIT: usize = TEXT_LIMIT * 6 + 256;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DictationError {
    #[cfg(not(windows))]
    #[error(
        "Install PipeWire tools and put {} on PATH.",
        platform::RECORDER_PROGRAM
    )]
    NoRecorder,
    #[error("{0} Open the clock settings and select Dictation.")]
    Settings(VoiceError),
    #[error("Could not start {RECORDER} recording: {0}")]
    Start(String),
    #[cfg(any(windows, test))]
    #[error("Could not start {RECORDER} recording: {0}")]
    Device(device::DeviceError),
    #[cfg(any(windows, test))]
    #[error("{RECORDER} does not answer. Check the default input.")]
    NoAnswer,
    #[cfg(any(windows, test))]
    #[error("{RECORDER} did not close the microphone.")]
    Close,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MicrophoneError {
    #[cfg(not(windows))]
    #[error("Install the recorder to check the microphone.")]
    NoRecorder,
    #[error("Could not start the audio recorder.")]
    Start,
    #[error("Microphone not detected. Check the default audio input.")]
    NotDetected,
    #[cfg(windows)]
    #[error(transparent)]
    Device(DeviceError),
}

impl From<DictationError> for MicrophoneError {
    fn from(error: DictationError) -> Self {
        match error {
            #[cfg(not(windows))]
            DictationError::NoRecorder => Self::NoRecorder,
            DictationError::Start(_) => Self::Start,
            #[cfg(windows)]
            DictationError::Device(error) if error != DeviceError::Missing => Self::Device(error),
            _ => Self::NotDetected,
        }
    }
}

/// Where the samples come from. The futures can be dropped without a loss of samples.
trait Source: Send {
    /// Add the next samples to `audio`. Zero bytes are the end.
    fn read(
        &mut self,
        audio: &mut Vec<u8>,
    ) -> impl Future<Output = Result<usize, DictationError>> + Send;
    /// Ask for the end. The last samples still come.
    fn stop(&mut self);
    /// Wait for a source that is at its end.
    fn close(&mut self) -> impl Future<Output = Result<(), DictationError>> + Send;
}

/// Read one sample and drop it. Also a quiet microphone gives samples.
pub async fn check_microphone(
    folder: &Path,
    environment: &Environment,
) -> Result<(), MicrophoneError> {
    let mut source = platform::open(folder, environment, ErrorOutput::Discard)?;
    let mut sample = Vec::new();
    let read = async {
        while sample.len() < SAMPLE_BYTES.into() {
            if source.read(&mut sample).await? == 0 {
                return Err(MicrophoneError::NotDetected);
            }
        }
        Ok(())
    };
    tokio::time::timeout(MICROPHONE_TIME, read)
        .await
        .unwrap_or(Err(MicrophoneError::NotDetected))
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

/// Transcribe one chunk of PCM.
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

/// RMS amplitude of little-endian 16-bit samples.
fn level(pcm: &[u8]) -> f32 {
    let (samples, _) = pcm.as_chunks::<2>();
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f32 = samples
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)).powi(2))
        .sum();
    (energy / samples.len() as f32).sqrt()
}

#[derive(Default)]
struct Chunker {
    noise: f32,
    steady_level: f32,
    steady_frames: usize,
    levels: Vec<f32>,
    voiced: usize,
    last_voice: usize,
    speech_level: f32,
}

impl Chunker {
    fn noise_gate(&self) -> f32 {
        self.noise * 1.45 + 32.0
    }

    fn is_voice(&self, rms: f32) -> bool {
        rms > self.noise_gate().max(self.speech_level * 0.45)
    }

    fn learn_background(&mut self, rms: f32, frames: usize) {
        // Quiet frames adapt quickly. An increase above the gate needs a
        // sustained, steady level so quiet speech at startup is kept.
        if (rms - self.steady_level).abs() > self.steady_level * 0.1 + 12.0 {
            self.steady_level = rms;
            self.steady_frames = 0;
        }
        self.steady_frames = (self.steady_frames + 1).min(MAX_FRAMES);
        if self.steady_frames >= STEADY_FRAMES && self.steady_level > self.noise {
            self.noise = self.steady_level;
            if self.steady_frames + MARGIN_FRAMES >= frames {
                // This entire candidate was steady background. Keep its tail
                // for Stop in case the gate missed a quiet sound.
                self.voiced = 0;
                self.last_voice = 0;
                self.speech_level = 0.0;
            }
        }
    }

    fn trim(&mut self, audio: &mut Vec<u8>, frames: usize) {
        if frames != 0 {
            audio.drain(..frames * FRAME_BYTES);
            self.levels.drain(..frames);
        }
    }

    fn take(&mut self, audio: &mut Vec<u8>, send: usize, consume: usize) -> Vec<u8> {
        let chunk = audio[..send * FRAME_BYTES].to_vec();
        audio.drain(..consume * FRAME_BYTES);
        self.levels.clear();
        self.voiced = 0;
        self.last_voice = 0;
        self.speech_level = 0.0;
        chunk
    }

    /// The end of the quietest 100 ms window in the final quarter. Prefer the
    /// longest chunk when the levels tie.
    fn valley(&self) -> usize {
        let end = self.levels.len();
        let last = &self.levels[end * 3 / 4..];
        let energy = |frames: &[f32]| frames.iter().map(|rms| rms * rms).sum::<f32>();
        let offset = last
            .windows(MARGIN_FRAMES)
            .rev()
            .enumerate()
            .min_by(|(_, a), (_, b)| energy(a).total_cmp(&energy(b)))
            .map_or(0, |(offset, _)| offset);
        end - offset
    }

    /// Analyze new frames once. Keep only a margin of silence before speech,
    /// and leave the part after a forced cut for the next chunk.
    fn next(&mut self, audio: &mut Vec<u8>) -> Option<Vec<u8>> {
        while let Some(frame) =
            audio.get(self.levels.len() * FRAME_BYTES..(self.levels.len() + 1) * FRAME_BYTES)
        {
            let rms = level(frame);
            self.levels.push(rms);
            self.learn_background(rms, self.levels.len());
            if self.is_voice(rms) {
                if self.voiced == 0 {
                    self.trim(audio, self.levels.len().saturating_sub(MARGIN_FRAMES + 1));
                }
                self.voiced += 1;
                self.last_voice = self.levels.len();
                // A loud transient must not set the threshold for the
                // rest of a phrase.
                self.speech_level += ((rms - self.speech_level) * 0.2).min(64.0);
            } else if rms <= self.noise_gate() {
                self.noise += (rms - self.noise) * 0.05;
            }
            if self.voiced == 0 {
                continue;
            }
            let frames = self.levels.len();
            let pause = if self.voiced >= SPEECH_FRAMES {
                PAUSE_FRAMES
            } else {
                SHORT_PAUSE_FRAMES
            };
            if frames - self.last_voice >= pause {
                let send = self.last_voice + MARGIN_FRAMES;
                let end = frames - MARGIN_FRAMES;
                // A relative pause can contain softer speech. Pass those
                // samples to the next chunk instead of trimming them as noise.
                let consume = if self.levels[send..end]
                    .iter()
                    .any(|rms| *rms > self.noise_gate())
                {
                    send
                } else {
                    end
                };
                return Some(self.take(audio, send, consume));
            }
            if frames >= MAX_FRAMES {
                let cut = self.valley();
                return Some(self.take(audio, cut, cut));
            }
        }
        if self.voiced == 0 {
            self.trim(audio, self.levels.len().saturating_sub(FLUSH_FRAMES));
        }
        None
    }

    fn flush(&mut self, audio: &mut Vec<u8>) -> Option<Vec<u8>> {
        let rest = &audio[self.levels.len() * FRAME_BYTES..];
        if (self.voiced == 0 && audio.len() < MIN_FLUSH_BYTES && !self.is_voice(level(rest)))
            || audio.iter().all(|byte| *byte == 0)
        {
            return None;
        }
        self.levels.clear();
        self.voiced = 0;
        self.last_voice = 0;
        self.speech_level = 0.0;
        Some(std::mem::take(audio))
    }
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

struct Recording<S> {
    settings: VoiceSettings,
    key: Option<String>,
    source: S,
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
        if let Some(error) = recorder_unavailable(environment) {
            return Err(error);
        }
        let key = api_key(&settings, environment).map_err(DictationError::Settings)?;
        let source = platform::open(folder, environment, ErrorOutput::Inherit)?;
        Ok(Self::record(source, settings, key))
    }

    fn record(
        source: impl Source + 'static,
        settings: VoiceSettings,
        key: Option<String>,
    ) -> (Self, mpsc::UnboundedReceiver<DictationEvent>) {
        let (control, commands) = watch::channel(Control::Record);
        let (state_sender, state) = watch::channel(DictationState {
            recording: true,
            ..DictationState::default()
        });
        let (events, receiver) = mpsc::unbounded_channel();
        let recording = Recording {
            settings,
            key,
            source,
            state: state_sender,
            events,
        };
        let task = tokio::spawn(recording.run(commands));
        let dictation = Self {
            control,
            state,
            task,
        };
        (dictation, receiver)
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

impl<S: Source> Recording<S> {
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
        let mut audio = Vec::new();
        let mut chunks = VecDeque::new();
        let mut pending: usize = 0;
        let mut chunker = Chunker::default();
        let mut request: Option<Request> = None;
        let mut recording = true;
        let mut capturing = true;
        loop {
            while let Some(chunk) = chunker.next(&mut audio) {
                pending += chunk.len();
                chunks.push_back(chunk);
            }
            if request.is_none() {
                let chunk = chunks.pop_front().or_else(|| {
                    if capturing {
                        None
                    } else {
                        chunker.flush(&mut audio)
                    }
                });
                if let Some(chunk) = chunk {
                    pending = pending.saturating_sub(chunk.len());
                    request = Some(Box::pin(transcribe(
                        self.settings.clone(),
                        self.key.clone(),
                        chunk,
                    )));
                } else if !capturing {
                    return self.source.close().await;
                }
            }
            if pending + audio.len() >= BUFFER_BYTES {
                return Err(DictationError::TooSlow);
            }
            tokio::select! {
                count = self.source.read(&mut audio), if capturing => match count? {
                    0 if recording => return Err(DictationError::CaptureEnded),
                    0 if !audio.len().is_multiple_of(SAMPLE_BYTES.into()) => {
                        return Err(DictationError::IncompleteSample);
                    }
                    0 => capturing = false,
                    _ => {}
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
                    self.source.stop();
                }
            }
        }
    }
}
