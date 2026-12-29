//! Video frames decoded off the window thread by ffprobe and ffmpeg.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;

use crate::preview::Pixels;

pub const NEEDS_FFMPEG: &str =
    "Video preview requires ffmpeg on PATH. Click Open to play externally.";
pub const BAD_VIDEO: &str = "Could not decode video. Click Open to play externally.";
const BUFFERED_FRAMES: usize = 2;
/// Avoid producing more frames than the window can consume in real time.
const MAX_PLAYBACK_FPS: f64 = 60.0;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoPreview {
    pub poster: Arc<Pixels>,
    pub width: u32,
    pub height: u32,
    pub duration_secs: Option<f64>,
    pub fps: f64,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<StreamInfo>,
    format: Option<FormatInfo>,
}

#[derive(Deserialize)]
struct StreamInfo {
    width: u32,
    height: u32,
    avg_frame_rate: String,
    r_frame_rate: String,
    duration: Option<String>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<i32>,
}

#[derive(Deserialize)]
struct FormatInfo {
    duration: Option<String>,
}

fn positive(text: &str) -> Option<f64> {
    let n: f64 = text.parse().ok()?;
    (n.is_finite() && n > 0.0).then_some(n)
}

fn rate(text: &str) -> Option<f64> {
    let (a, b) = text.split_once('/')?;
    let fps = positive(a)? / positive(b)?;
    (fps.is_finite() && fps > 0.0).then_some(fps)
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn start_error(error: io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::NotFound {
        NEEDS_FFMPEG
    } else {
        BAD_VIDEO
    }
}

fn dimensions(width: u32, height: u32, side: u32) -> (u32, u32) {
    let scale = (f64::from(side) / f64::from(width.max(height))).min(1.0);
    let even = |n: u32| ((f64::from(n) * scale) as u32 & !1).max(2);
    (even(width), even(height))
}

fn decoder(program: &Path, path: &Path, start: f64, pixels: &Pixels, fps: Option<f64>) -> Command {
    let mut command = command(program);
    let scale = format!("scale={}:{}:flags=bilinear", pixels.width, pixels.height);
    let filter = match fps {
        Some(fps) => format!("fps={fps},{scale}"),
        None => scale,
    };
    command
        .args(["-nostdin", "-v", "error", "-filter_threads", "1", "-ss"])
        .arg(start.to_string())
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf"])
        .arg(filter)
        .args(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .stdout(Stdio::piped());
    command
}

pub fn probe(path: &Path, side: u32) -> Result<VideoPreview, &'static str> {
    read_preview(Path::new("ffprobe"), Path::new("ffmpeg"), path, side)
}

fn read_preview(
    ffprobe: &Path,
    ffmpeg: &Path,
    path: &Path,
    side: u32,
) -> Result<VideoPreview, &'static str> {
    let output = command(ffprobe)
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-select_streams",
            "V:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate,r_frame_rate,duration:stream_side_data=rotation:format=duration",
            "-of",
            "json",
            "-i",
        ])
        .arg(path)
        .output()
        .map_err(start_error)?;
    if !output.status.success() {
        return Err(BAD_VIDEO);
    }
    let probe: Probe = serde_json::from_slice(&output.stdout).map_err(|_| BAD_VIDEO)?;
    let stream = probe.streams.first().ok_or(BAD_VIDEO)?;
    // FFmpeg autorotates the video before the scale filter.
    let rotation = stream.side_data_list.iter().find_map(|data| data.rotation);
    let (width, height) = match rotation.map(|angle| angle.rem_euclid(360)) {
        Some(90 | 270) => (stream.height, stream.width),
        _ => (stream.width, stream.height),
    };
    if width == 0 || height == 0 {
        return Err(BAD_VIDEO);
    }
    let fps = rate(&stream.avg_frame_rate)
        .or_else(|| rate(&stream.r_frame_rate))
        .unwrap_or(30.0);
    let duration_secs = stream.duration.as_deref().and_then(positive).or_else(|| {
        probe
            .format
            .as_ref()?
            .duration
            .as_deref()
            .and_then(positive)
    });
    let (wide, high) = dimensions(width, height, side);
    let mut poster = Pixels::new(wide, high, Vec::new());
    let output = decoder(ffmpeg, path, 0.0, &poster, None)
        .args(["-frames:v", "1", "-"])
        .output()
        .map_err(start_error)?;
    if !output.status.success() || output.stdout.len() != wide as usize * high as usize * 4 {
        return Err(BAD_VIDEO);
    }
    poster.rgba = output.stdout;
    Ok(VideoPreview {
        poster: Arc::new(poster),
        width,
        height,
        duration_secs,
        fps,
    })
}

type Frame = Result<Vec<u8>, &'static str>;

#[derive(Debug, Default)]
struct Process {
    stopped: bool,
    child: Option<Child>,
}

#[derive(Debug)]
struct Decoder {
    frames: Option<Receiver<Frame>>,
    child: Arc<Mutex<Process>>,
    worker: Option<JoinHandle<()>>,
}

impl Decoder {
    fn start(mut command: Command, bytes: usize) -> Self {
        let (sender, frames) = mpsc::sync_channel(BUFFERED_FRAMES);
        let child = Arc::new(Mutex::new(Process::default()));
        let process = Arc::clone(&child);
        let worker = thread::spawn(move || {
            let result = (|| {
                let mut child = command.spawn().map_err(start_error)?;
                let mut reader = BufReader::new(child.stdout.take().expect("piped stdout"));
                {
                    let mut process = process.lock().unwrap();
                    if process.stopped {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Ok(());
                    }
                    process.child = Some(child);
                }
                loop {
                    if reader.fill_buf().map_err(|_| BAD_VIDEO)?.is_empty() {
                        break;
                    }
                    let mut frame = vec![0; bytes];
                    reader.read_exact(&mut frame).map_err(|_| BAD_VIDEO)?;
                    if sender.send(Ok(frame)).is_err() {
                        return Ok(());
                    }
                }
                // Do not wait with the mutex held: Stop must still be able to kill the child.
                loop {
                    let status = process.lock().unwrap().child.as_mut().unwrap().try_wait();
                    match status.map_err(|_| BAD_VIDEO)? {
                        Some(status) if status.success() => return Ok(()),
                        Some(_) => return Err(BAD_VIDEO),
                        None => thread::sleep(Duration::from_millis(5)),
                    }
                }
            })();
            if let Some(mut child) = process.lock().unwrap().child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            if let Err(error) = result {
                let _ = sender.send(Err(error));
            }
        });
        Self {
            frames: Some(frames),
            child,
            worker: Some(worker),
        }
    }

    fn next(&self) -> Result<Frame, TryRecvError> {
        self.frames.as_ref().unwrap().try_recv()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // Synchronize with publication, including a stop before spawn completes.
        self.frames.take();
        // The worker can be blocked on stdout or on its bounded channel.
        {
            let mut process = self.child.lock().unwrap();
            process.stopped = true;
            if let Some(child) = &mut process.child {
                let _ = child.kill();
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// A player for one path and one probe result. Times passed to tick are in seconds
/// from the same monotonic clock.
#[derive(Debug)]
pub struct VideoPlayer {
    path: PathBuf,
    video: VideoPreview,
    frame: Arc<Pixels>,
    stream: Option<Decoder>,
    retiring: Option<JoinHandle<()>>,
    seek_to: Option<f64>,
    /// The decoder has no picture yet.
    is_starting: bool,
    position_secs: f64,
    next_position: f64,
    due: Option<f64>,
    playing: bool,
    looping: bool,
    ended: bool,
    needs_frame: bool,
    error: Option<&'static str>,
}

impl VideoPlayer {
    pub fn new(path: &Path, video: &VideoPreview) -> Self {
        let poster = &video.poster;
        Self {
            path: path.to_owned(),
            video: video.clone(),
            frame: Arc::new(Pixels::new(
                poster.width,
                poster.height,
                poster.rgba.clone(),
            )),
            stream: None,
            retiring: None,
            seek_to: None,
            is_starting: false,
            position_secs: 0.0,
            next_position: 0.0,
            due: None,
            playing: false,
            looping: false,
            ended: false,
            needs_frame: false,
            error: None,
        }
    }

    pub fn frame(&self) -> &Arc<Pixels> {
        &self.frame
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn position_secs(&self) -> f64 {
        self.position_secs
    }
    pub fn duration_secs(&self) -> Option<f64> {
        self.video.duration_secs
    }
    pub fn fps(&self) -> f64 {
        self.video.fps
    }
    fn playback_fps(&self) -> f64 {
        self.fps().min(MAX_PLAYBACK_FPS)
    }
    pub fn looping(&self) -> bool {
        self.looping
    }
    pub fn ended(&self) -> bool {
        self.ended
    }
    /// The picture of the last seek is not there yet.
    pub fn is_loading(&self) -> bool {
        self.needs_frame
    }
    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn play(&mut self) {
        if self.playing {
            return;
        }
        if self.ended {
            self.seek(0.0);
        }
        self.playing = true;
        self.due = None;
        if self.stream.is_none() && self.seek_to.is_none() {
            self.seek(self.position_secs);
        }
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.due = None;
    }

    pub fn toggle(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, secs: f64) {
        if !secs.is_finite() {
            return;
        }
        let last = self
            .duration_secs()
            .map_or(f64::MAX, |end| (end - self.playback_fps().recip()).max(0.0));
        let target = secs.clamp(0.0, last);
        self.position_secs = target;
        self.seek_to = Some(target);
        self.error = None;
        self.ended = false;
        self.needs_frame = true;
    }

    pub fn stop(&mut self) {
        self.stop_streams();
        self.seek_to = None;
        self.pause();
        self.ended = false;
        self.error = None;
        self.needs_frame = false;
        self.position_secs = 0.0;
        self.latch(self.video.poster.rgba.clone());
    }

    fn stop_streams(&mut self) {
        self.is_starting = false;
        self.stream = None;
        if let Some(worker) = self.retiring.take() {
            let _ = worker.join();
        }
    }

    fn apply_seek(&mut self) -> bool {
        if self.seek_to.is_none() {
            return true;
        }
        // A drag seeks in each frame. Each decoder gives one picture before the next one starts, so that the
        // picture follows the drag.
        if self.is_starting {
            return true;
        }
        if let Some(stream) = self.stream.take() {
            // Killing and reaping the previous child can wait. Only Stop and Drop join
            // this worker synchronously. A later seek replaces the pending target.
            self.retiring = Some(thread::spawn(move || drop(stream)));
        }
        if let Some(worker) = &self.retiring {
            if !worker.is_finished() {
                return false;
            }
            // The child has been reaped. Dropping this finished handle does not wait.
            self.retiring = None;
        }
        let start = self.seek_to.take().expect("pending seek");
        self.next_position = start;
        self.due = None;
        self.needs_frame = true;
        let mut command = decoder(
            Path::new("ffmpeg"),
            &self.path,
            start,
            &self.frame,
            Some(self.playback_fps()),
        );
        command.arg("-");
        self.stream = Some(Decoder::start(command, self.frame.rgba.len()));
        self.is_starting = true;
        true
    }

    fn latch(&mut self, rgba: Vec<u8>) {
        self.frame = Arc::new(Pixels {
            rgba,
            version: self.frame.version + 1,
            ..*self.frame
        });
    }

    /// Take ready frames without waiting on the decoder. Returns true if the
    /// caller should draw another frame, including while a paused seek loads.
    pub fn tick(&mut self, elapsed: f64) -> bool {
        if !self.needs_frame && !self.playing {
            return false;
        }
        if !self.apply_seek() {
            return true;
        }
        let interval = self.playback_fps().recip();
        // A hidden window or a stalled decoder can miss more time than the buffer holds.
        // Resume at the next frame and discard the old timing debt.
        if self
            .due
            .is_some_and(|due| elapsed - due >= interval * BUFFERED_FRAMES as f64)
        {
            self.due = None;
        }
        let mut changed = false;
        for _ in 0..BUFFERED_FRAMES {
            if self.due.is_some_and(|due| elapsed < due) || (!self.playing && !self.needs_frame) {
                break;
            }
            let Some(stream) = &self.stream else { break };
            let next = stream.next();
            if !matches!(next, Err(TryRecvError::Empty)) {
                self.is_starting = false;
            }
            if self.seek_to.is_some() {
                // The place is already the one of the next seek.
                if let Ok(Ok(frame)) = next {
                    self.latch(frame);
                }
                return true;
            }
            match next {
                Ok(Ok(frame)) => {
                    self.latch(frame);
                    changed = true;
                    self.needs_frame = false;
                    self.position_secs = self.next_position;
                    self.next_position += interval;
                    self.due = Some(self.due.unwrap_or(elapsed) + interval);
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    self.stream = None;
                    self.needs_frame = false;
                    self.pause();
                    return true;
                }
                Err(TryRecvError::Disconnected) => {
                    if self.looping && self.playing && !self.needs_frame {
                        self.seek(0.0);
                    } else {
                        self.stream = None;
                        self.needs_frame = false;
                        self.ended = true;
                        self.pause();
                    }
                    return true;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        changed || self.playing || self.needs_frame
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop_streams();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn until(mut condition: impl FnMut() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "video did not become ready"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn fixture(path: &Path) -> bool {
        fixture_at_rate(path, 10)
    }

    fn fixture_at_rate(path: &Path, fps: u32) -> bool {
        for program in ["ffprobe", "ffmpeg"] {
            match command(Path::new(program)).arg("-version").output() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
                result => assert!(result.unwrap().status.success()),
            }
        }
        let status = command(Path::new("ffmpeg"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=red:s=64x48:r={fps}:d=0.5"),
                "-threads",
                "1",
                "-c:v",
                "mpeg4",
            ])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
        true
    }

    #[test]
    fn missing_video_tools_have_a_preview_note() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing-executable");
        let path = folder.path().join("red.mp4");
        assert_eq!(
            read_preview(&missing, &missing, &path, 1280),
            Err(NEEDS_FFMPEG)
        );
        if fixture(&path) {
            assert_eq!(
                read_preview(Path::new("ffprobe"), &missing, &path, 1280),
                Err(NEEDS_FFMPEG)
            );
        }
    }

    #[test]
    fn a_clip_has_a_poster_and_plays_pauses_seeks_and_loops() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("red.mp4");
        if !fixture(&path) {
            return;
        }
        let video = probe(&path, 24).unwrap();
        assert_eq!((video.width, video.height), (64, 48));
        assert_eq!((video.poster.width, video.poster.height), (24, 18));
        assert_eq!(video.duration_secs, Some(0.5));
        assert_eq!(video.fps, 10.0);
        let [red, green, blue, alpha] = video.poster.rgba[..4] else {
            panic!("no poster")
        };
        assert!(red > 240 && green < 12 && blue < 12 && alpha == 255);
        let mut player = VideoPlayer::new(&path, &video);
        let id = player.frame().id;
        player.play();
        until(|| {
            player.tick(1.0);
            player.frame().version == 1
        });
        player.tick(1.05);
        assert_eq!(player.frame().version, 1, "the next frame is not due");
        until(|| {
            player.tick(1.12);
            player.frame().version == 2
        });
        assert_eq!(player.frame().id, id);
        assert_eq!(player.position_secs(), 0.1);
        player.pause();
        assert!(!player.tick(5.0));
        assert_eq!(player.position_secs(), 0.1);
        let before = player.frame().version;
        player.seek(0.3);
        until(|| {
            player.tick(5.0);
            player.frame().version > before
        });
        assert!(!player.playing());
        assert_eq!(player.position_secs(), 0.3);
        player.play();
        until(|| {
            player.tick(6.0);
            player.tick(6.2);
            player.ended()
        });
        assert!(!player.playing());
        player.set_looping(true);
        player.play();
        let mut now = 7.0;
        let mut reached_end = false;
        until(|| {
            now += 0.12;
            player.tick(now);
            reached_end |= player.position_secs() >= 0.4;
            reached_end && player.position_secs() <= 0.1 && !player.needs_frame
        });
        assert!(player.playing() && !player.ended());
        assert_eq!(player.frame().id, id);
        assert_eq!(player.error(), None);
    }

    #[test]
    fn phone_rotation_sets_the_display_dimensions_for_poster_and_playback() {
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("red.mp4");
        if !fixture(&original) {
            return;
        }
        let path = folder.path().join("portrait.mp4");
        let status = command(Path::new("ffmpeg"))
            .args(["-nostdin", "-v", "error", "-display_rotation", "90", "-i"])
            .arg(&original)
            .args(["-c", "copy"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let video = probe(&path, 32).unwrap();
        assert_eq!((video.width, video.height), (48, 64));
        assert_eq!((video.poster.width, video.poster.height), (24, 32));
        let mut player = VideoPlayer::new(&path, &video);
        player.play();
        until(|| {
            player.tick(0.0);
            player.frame().version > 0
        });
        assert_eq!((player.frame().width, player.frame().height), (24, 32));
    }

    #[test]
    fn a_gap_between_ticks_does_not_speed_up_playback() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("red.mp4");
        if !fixture(&path) {
            return;
        }
        let video = probe(&path, 1280).unwrap();
        let mut player = VideoPlayer::new(&path, &video);
        player.play();
        until(|| {
            player.tick(0.0);
            player.frame().version == 1
        });
        until(|| {
            player.tick(4.0);
            player.frame().version >= 2
        });
        assert_eq!(player.position_secs(), 0.1);
        assert!(player.tick(4.05));
        assert_eq!(player.frame().version, 2);
    }

    #[test]
    fn a_high_source_frame_rate_keeps_the_original_playback_speed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("fast.mp4");
        if !fixture_at_rate(&path, 240) {
            return;
        }
        let video = probe(&path, 1280).unwrap();
        assert_eq!(video.fps, 240.0);
        let mut player = VideoPlayer::new(&path, &video);
        player.play();
        for index in 0_u32..30 {
            until(|| {
                player.tick(f64::from(index) * (1.0 / 60.0 + 0.00001));
                player.frame().version > u64::from(index)
            });
        }
        assert!((player.position_secs() - 29.0 / 60.0).abs() < 0.001);
        until(|| {
            player.tick(0.51);
            player.ended()
        });
        assert_eq!(player.frame().version, 30);
    }

    #[test]
    fn paused_scrubbing_keeps_the_last_frame_and_coalesces_seeks() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("red.mp4");
        if !fixture(&path) {
            return;
        }
        let video = probe(&path, 1280).unwrap();
        let mut player = VideoPlayer::new(&path, &video);
        let poster = Arc::clone(player.frame());
        let (_, frames) = mpsc::channel();
        let (finish, wait) = mpsc::channel();
        player.stream = Some(Decoder {
            frames: Some(frames),
            child: Arc::default(),
            worker: Some(thread::spawn(move || {
                let _ = wait.recv_timeout(Duration::from_secs(3));
            })),
        });

        player.seek(0.1);
        assert!(player.tick(1.0));
        assert!(
            player
                .retiring
                .as_ref()
                .is_some_and(|worker| !worker.is_finished())
        );
        assert!(player.stream.is_none());
        player.seek(0.2);
        player.seek(0.3);
        assert!(player.tick(1.0));
        assert!(Arc::ptr_eq(player.frame(), &poster));
        assert_eq!(player.seek_to, Some(0.3));
        finish.send(()).unwrap();
        until(|| {
            player.tick(1.0);
            player.frame().version > poster.version
        });
        assert_eq!(player.position_secs(), 0.3);
        assert!(!player.playing());
        assert!(player.retiring.is_none());
    }

    #[test]
    fn a_drag_shows_pictures_before_it_ends() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("red.mp4");
        if !fixture(&path) {
            return;
        }
        let video = probe(&path, 1280).unwrap();
        let mut player = VideoPlayer::new(&path, &video);
        let mut step = 0;
        until(|| {
            step += 1;
            player.seek(f64::from(step % 20) / 100.0);
            player.tick(1.0);
            player.frame().version >= 3
        });
        assert!(player.is_loading());
        player.seek(0.3);
        until(|| {
            player.tick(1.0);
            !player.is_loading()
        });
        assert_eq!(player.position_secs(), 0.3);
    }

    #[test]
    fn stopping_and_dropping_reap_the_decoder() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("red.mp4");
        if !fixture(&path) {
            return;
        }
        let video = probe(&path, 1280).unwrap();
        let mut player = VideoPlayer::new(&path, &video);
        // Stop may run before the worker publishes its child.
        player.play();
        player.tick(0.0);
        let early = Arc::clone(&player.stream.as_ref().unwrap().child);
        player.stop();
        assert!(early.lock().unwrap().child.is_none());
        assert_eq!(player.position_secs(), 0.0);

        player.play();
        player.tick(0.0);
        let active = Arc::clone(&player.stream.as_ref().unwrap().child);
        let mut pid = None;
        until(|| {
            pid = active.lock().unwrap().child.as_ref().map(Child::id);
            pid.is_some()
        });
        drop(player);
        assert!(active.lock().unwrap().child.is_none());
        #[cfg(target_os = "linux")]
        assert!(!Path::new("/proc").join(pid.unwrap().to_string()).exists());
    }
}
