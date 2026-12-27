//! Play the sounds of the office, and a sound file for the user.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use office_core::resources::Resources;
use office_sim::cues::Cue;
use raylib::prelude::{Music, RaylibAudio, RaylibHandle, Sound};

const FOLDER: &str = "assets/office/sfx";
const EXTENSION: &str = "wav";
const SOUND_TYPE: &str = ".wav";
/// Of the sounds of the office. A file plays as it is.
const VOLUME: f32 = 0.49;
/// Up and down, in parts of `PITCH_UNIT`.
const PITCH_JITTER: i32 = 40;
const PITCH_UNIT: f32 = 1000.0;
const THREAD: &str = "sounds";
/// Nobody wants to hear a sound so late, for example after a slow start of the device.
const LATE: Duration = Duration::from_millis(300);
/// PipeWire can wait forever when a device opens or closes. The app must end nevertheless.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);
/// The device needs the next part of a file in time.
const FILE_STEP: Duration = Duration::from_millis(10);

/// A place in a file from which it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    /// No two starts have the same number.
    pub number: u64,
    /// Seconds from the start of the file.
    pub at: f32,
}

impl Start {
    pub fn new(at: f32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            at,
        }
    }
}

/// The file that the user hears.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub path: PathBuf,
    pub start: Start,
    /// False for a pause.
    pub plays: bool,
}

/// How far the player is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    /// The number of the start.
    pub number: u64,
    /// Seconds from the start of the file. `None` if it plays no more.
    pub at: Option<f32>,
}

/// One text for all files, so that the user reads only one notice.
fn missing_files(errors: &[String]) -> Option<String> {
    (!errors.is_empty()).then(|| format!("Could not load all sounds.\n{}", errors.join("\n")))
}

/// The same sound starts again only after its cooldown.
#[derive(Default)]
struct Cooldowns(HashMap<Cue, Instant>);

impl Cooldowns {
    /// Returns false if the sound must wait.
    fn start(&mut self, cue: Cue, now: Instant) -> bool {
        if self.0.get(&cue).is_some_and(|ready| now < *ready) {
            return false;
        }
        let cooldown = Duration::from_millis(cue.cooldown_ms().into());
        self.0.insert(cue, now + cooldown);
        true
    }
}

/// What the player must do.
enum Request {
    Cue { cue: Cue, pitch: f32, at: Instant },
    Track(Option<Track>),
}

enum Report {
    /// A text for the user.
    Problem(String),
    Heard(Heard),
}

/// The place in a file. Raylib counts from zero again while the device plays the last part.
#[derive(Clone, Copy, Debug)]
struct Place {
    at: f32,
    /// Seconds of the file.
    length: f32,
}

impl Place {
    /// Take the next count. The place never goes back.
    fn advance(&mut self, counted: f32) -> f32 {
        let is_at_end = self.at - counted > self.length / 2.0;
        let next = if is_at_end { self.length } else { counted };
        self.at = next.max(self.at);
        self.at
    }
}

/// A file in the player.
struct Tape<'a> {
    music: Music<'a>,
    /// The music reads them until it is gone, so they must be the later field.
    _bytes: Vec<u8>,
    track: Track,
    place: Place,
}

impl<'a> Tape<'a> {
    fn load(device: &'a RaylibAudio, track: Track) -> Result<Self, String> {
        let error = |error: String| format!("Could not play {}: {error}", track.path.display());
        let bytes = std::fs::read(&track.path).map_err(|e| error(e.to_string()))?;
        let extension = track.path.extension().unwrap_or_default();
        let kind = format!(".{}", extension.to_string_lossy().to_lowercase());
        let mut music = device
            .new_music_from_memory(&kind, &bytes)
            .map_err(|e| error(e.to_string()))?;
        music.set_looping(false);
        let length = music.get_time_length();
        let mut tape = Self {
            music,
            _bytes: bytes,
            track,
            place: Place { at: 0.0, length },
        };
        tape.start();
        Ok(tape)
    }

    /// Raylib starts to count at zero when a file plays, so the seek comes later.
    fn start(&mut self) {
        self.place.at = self.track.start.at;
        self.music.stop_stream();
        self.music.play_stream();
        if self.track.start.at > 0.0 {
            self.music.seek_stream(self.track.start.at);
        }
        if !self.track.plays {
            self.music.pause_stream();
        }
    }

    fn change(&mut self, track: Track) {
        let old = std::mem::replace(&mut self.track, track);
        if old.start != self.track.start {
            self.start();
        } else if self.track.plays {
            self.music.resume_stream();
        } else {
            self.music.pause_stream();
        }
    }

    /// Give the next part to the device.
    fn update(&mut self) -> Heard {
        self.music.update_stream();
        let plays = self.music.is_stream_playing();
        Heard {
            number: self.track.start.number,
            at: plays.then(|| self.place.advance(self.music.get_time_played())),
        }
    }
}

/// Returns the sounds that work, and a text for the user if some do not work.
fn load<'a>(device: &'a RaylibAudio, folder: &Path) -> (HashMap<Cue, Sound<'a>>, Option<String>) {
    let mut sounds = HashMap::new();
    let mut errors = Vec::new();
    for cue in Cue::ALL {
        let path = folder.join(cue.file()).with_extension(EXTENSION);
        let sound = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                device
                    .new_wave_from_memory(SOUND_TYPE, &bytes)
                    .and_then(|wave| device.new_sound_from_wave(&wave))
                    .map_err(|error| error.to_string())
            });
        match sound {
            Ok(sound) => {
                sound.set_volume(VOLUME);
                sounds.insert(*cue, sound);
            }
            Err(error) => errors.push(format!("{}: {error}", path.display())),
        }
    }
    (sounds, missing_files(&errors))
}

/// The work of the player thread, until the window is gone.
fn play_all(folder: &Path, requests: &Receiver<Request>, reports: &Sender<Report>) {
    let device = match RaylibAudio::init_audio_device() {
        Ok(device) => device,
        Err(error) => {
            // Nobody reads this at the end of the app.
            let _ = reports.send(Report::Problem(format!(
                "Could not open the audio device. There are no sounds. {error}"
            )));
            return;
        }
    };
    let (sounds, problem) = load(&device, folder);
    if let Some(problem) = problem {
        let _ = reports.send(Report::Problem(problem));
    }
    let mut tape: Option<Tape> = None;
    loop {
        let plays = tape.as_ref().is_some_and(|tape| tape.track.plays);
        let request = if plays {
            match requests.recv_timeout(FILE_STEP) {
                Ok(request) => Some(request),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match requests.recv() {
                Ok(request) => Some(request),
                Err(_) => break,
            }
        };
        // A seek can be slow, so only the last one counts.
        let mut wanted = None;
        for request in request.into_iter().chain(requests.try_iter()) {
            match request {
                Request::Cue { cue, pitch, at } => {
                    if let Some(sound) = sounds.get(&cue).filter(|_| at.elapsed() < LATE) {
                        sound.set_pitch(pitch);
                        sound.play();
                    }
                }
                Request::Track(track) => wanted = Some(track),
            }
        }
        match wanted {
            None => {}
            Some(None) => tape = None,
            Some(Some(track)) => match &mut tape {
                Some(tape) if tape.track.path == track.path => tape.change(track),
                _ => {
                    // The old file goes first.
                    drop(tape.take());
                    let number = track.start.number;
                    match Tape::load(&device, track) {
                        Ok(new) => tape = Some(new),
                        Err(problem) => {
                            let _ = reports.send(Report::Problem(problem));
                            let _ = reports.send(Report::Heard(Heard { number, at: None }));
                        }
                    }
                }
            },
        }
        if let Some(playing) = tape.as_mut().filter(|tape| tape.track.plays) {
            let heard = playing.update();
            let _ = reports.send(Report::Heard(heard));
            if heard.at.is_none() {
                tape = None;
            }
        }
    }
}

struct Player {
    requests: Option<Sender<Request>>,
    reports: Receiver<Report>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    fn start(folder: PathBuf) -> std::io::Result<Self> {
        Self::with(move |requests, reports| play_all(&folder, requests, reports))
    }

    fn with(
        work: impl FnOnce(&Receiver<Request>, &Sender<Report>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, received) = channel();
        let (sender, reports) = channel();
        let thread = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || work(&received, &sender))?;
        Ok(Self {
            requests: Some(requests),
            reports,
            thread: Some(thread),
        })
    }
}

impl Player {
    /// Returns false if the device does not close in time.
    fn close(&mut self) -> bool {
        self.requests = None;
        let end = Instant::now() + CLOSE_LIMIT;
        loop {
            // The thread drops its sender after it closed the device.
            match self
                .reports
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => return false,
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        true
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if !self.close() {
            eprintln!("office: The audio device did not close.");
        }
    }
}

/// The first sound starts a thread, because the audio device can need a long time to open.
pub struct Sounds {
    folder: PathBuf,
    player: Option<Player>,
    has_failed: bool,
    cooldowns: Cooldowns,
    /// The last one that the player got.
    track: Option<Track>,
    heard: Option<Heard>,
}

impl Sounds {
    pub fn new(resources: &Resources) -> Self {
        Self {
            folder: resources.path(FOLDER),
            player: None,
            has_failed: false,
            cooldowns: Cooldowns::default(),
            track: None,
            heard: None,
        }
    }

    /// The state of the track that `play` got.
    pub fn heard(&self) -> Option<Heard> {
        self.heard
    }

    /// Start the cues, and play the track until another one or none comes. Returns a problem with the
    /// device or the files for the user. Each problem comes only one time.
    pub fn play(
        &mut self,
        window: &RaylibHandle,
        cues: &[Cue],
        track: Option<&Track>,
    ) -> Option<String> {
        // The user pressed a button for a track, so a broken device gets one more try.
        let starts_track = track.is_some_and(|track| track.plays) && track != self.track.as_ref();
        let needs_player = starts_track || !cues.is_empty() && !self.has_failed;
        if needs_player && self.player.is_none() {
            match Player::start(self.folder.clone()) {
                Ok(player) => self.player = Some(player),
                Err(error) => {
                    self.track = track.cloned();
                    self.fail();
                    return Some(format!("Could not start the sounds: {error}"));
                }
            }
        }
        self.change_track(track);
        let at = Instant::now();
        for cue in cues {
            if self.player.is_some() && self.cooldowns.start(*cue, at) {
                let jitter: i32 = window.get_random_value(-PITCH_JITTER..=PITCH_JITTER);
                let pitch = 1.0 + jitter as f32 / PITCH_UNIT;
                let cue = *cue;
                self.send(Request::Cue { cue, pitch, at });
            }
        }
        self.read_reports()
    }

    fn send(&self, request: Request) {
        let requests = self.player.as_ref().and_then(|it| it.requests.as_ref());
        if let Some(requests) = requests {
            // Without a device the player has ended. `read_reports` sees it.
            let _ = requests.send(request);
        }
    }

    fn change_track(&mut self, track: Option<&Track>) {
        if track != self.track.as_ref() {
            self.track = track.cloned();
            self.send(Request::Track(self.track.clone()));
        }
    }

    /// There is no player any more, so the track has ended too.
    fn fail(&mut self) {
        self.player = None;
        self.has_failed = true;
        self.heard = self.track.as_ref().map(|track| Heard {
            number: track.start.number,
            at: None,
        });
    }

    fn read_reports(&mut self) -> Option<String> {
        loop {
            match self.player.as_ref()?.reports.try_recv() {
                Ok(Report::Heard(heard)) => self.heard = Some(heard),
                Ok(Report::Problem(problem)) => return Some(problem),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => self.fail(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_missing_files_give_one_notice() {
        assert_eq!(missing_files(&[]), None);
        let text = missing_files(&["a.wav: gone".into(), "b.wav: gone".into()]).unwrap();
        assert_eq!(text, "Could not load all sounds.\na.wav: gone\nb.wav: gone");
    }

    #[test]
    fn a_device_that_hangs_does_not_stop_the_exit() {
        let (_never, forever) = channel::<()>();
        let mut player = Player::with(move |_, _| {
            let _ = forever.recv();
        })
        .unwrap();
        let start = Instant::now();
        assert!(!player.close());
        assert!(start.elapsed() < 3 * CLOSE_LIMIT);
    }

    #[test]
    fn the_exit_waits_until_the_device_is_closed() {
        let (closed, sees_closed) = channel();
        let mut player = Player::with(move |requests, reports| {
            while requests.recv().is_ok() {}
            let late = Report::Problem("A late problem.".to_owned());
            reports.send(late).unwrap();
            thread::sleep(CLOSE_LIMIT / 10);
            closed.send(()).unwrap();
        })
        .unwrap();
        assert!(player.close());
        assert!(sees_closed.try_recv().is_ok());
    }

    #[test]
    fn each_sound_has_its_own_cooldown() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut cooldowns = Cooldowns::default();
        assert!(cooldowns.start(Cue::UiClick, start));
        assert!(!cooldowns.start(Cue::UiClick, start));
        assert!(cooldowns.start(Cue::UiHover, start));
        assert!(!cooldowns.start(Cue::UiClick, after(79)));
        // A sound that had to wait does not start the time again.
        assert!(cooldowns.start(Cue::UiClick, after(80)));
        assert!(!cooldowns.start(Cue::UiClick, after(159)));
        for cue in Cue::ALL {
            assert!((80..=150).contains(&cue.cooldown_ms()), "{cue:?}");
        }
    }

    fn sounds(work: impl FnOnce(&Receiver<Request>, &Sender<Report>) + Send + 'static) -> Sounds {
        Sounds {
            folder: PathBuf::new(),
            player: Some(Player::with(work).unwrap()),
            has_failed: false,
            cooldowns: Cooldowns::default(),
            track: None,
            heard: None,
        }
    }

    fn track(at: f32) -> Track {
        Track {
            path: "a.wav".into(),
            start: Start::new(at),
            plays: true,
        }
    }

    #[test]
    fn the_player_gets_each_track_one_time() {
        let (sender, tracks) = channel();
        let mut sounds = sounds(move |requests, _| {
            for request in requests {
                if let Request::Track(track) = request {
                    sender.send(track).unwrap();
                }
            }
        });
        let (first, second) = (track(0.0), track(2.0));
        assert_ne!(first.start.number, second.start.number);
        for track in [None, Some(&first), Some(&first), Some(&second), None, None] {
            sounds.change_track(track);
        }
        assert!(sounds.player.take().unwrap().close());
        let got: Vec<_> = tracks.iter().collect();
        assert_eq!(got, [Some(first), Some(second), None]);
    }

    #[test]
    fn the_place_stays_at_the_end_while_the_last_part_plays() {
        let mut place = Place {
            at: 2.5,
            length: 3.0,
        };
        // The device still has a part from before the seek.
        let counted = [2.4, 2.6, 2.9, 0.1, 0.2, 2.9];
        let places = counted.map(|counted| place.advance(counted));
        assert_eq!(places, [2.5, 2.6, 2.9, 3.0, 3.0, 3.0]);
    }

    #[test]
    fn a_track_ends_if_the_device_does_not_open() {
        let mut sounds = sounds(|_, reports| {
            let problem = Report::Problem("No device.".to_owned());
            reports.send(problem).unwrap();
        });
        let track = track(0.0);
        sounds.change_track(Some(&track));
        let mut problems = Vec::new();
        while sounds.player.is_some() {
            problems.extend(sounds.read_reports());
        }
        assert_eq!(problems, ["No device."]);
        let number = track.start.number;
        assert_eq!(sounds.heard(), Some(Heard { number, at: None }));
        assert!(sounds.has_failed);
    }
}
