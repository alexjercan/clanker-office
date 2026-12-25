//! Play the sounds of the office.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use office_core::resources::Resources;
use office_sim::cues::Cue;
use raylib::prelude::{RaylibAudio, RaylibHandle, Sound};

const FOLDER: &str = "assets/office/sfx";
const EXTENSION: &str = "wav";
const SOUND_TYPE: &str = ".wav";
const VOLUME: f32 = 0.49;
/// Up and down, in parts of `PITCH_UNIT`.
const PITCH_JITTER: i32 = 40;
const PITCH_UNIT: f32 = 1000.0;
const THREAD: &str = "sounds";
/// Nobody wants to hear a sound so late, for example after a slow start of the device.
const LATE: Duration = Duration::from_millis(300);
/// PipeWire can wait forever when a device opens or closes. The app must end nevertheless.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);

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

/// A sound that the player must start.
struct Request {
    cue: Cue,
    pitch: f32,
    at: Instant,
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
                sounds.insert(*cue, sound);
            }
            Err(error) => errors.push(format!("{}: {error}", path.display())),
        }
    }
    (sounds, missing_files(&errors))
}

/// The work of the player thread, until the window is gone.
fn play_all(folder: &Path, requests: &Receiver<Request>, problems: &Sender<String>) {
    let device = match RaylibAudio::init_audio_device() {
        Ok(device) => device,
        Err(error) => {
            // Nobody reads this at the end of the app.
            let _ = problems.send(format!(
                "Could not open the audio device. There are no sounds. {error}"
            ));
            return;
        }
    };
    device.set_master_volume(VOLUME);
    let (sounds, problem) = load(&device, folder);
    if let Some(problem) = problem {
        let _ = problems.send(problem);
    }
    while let Ok(Request { cue, pitch, at }) = requests.recv() {
        let Some(sound) = sounds.get(&cue).filter(|_| at.elapsed() < LATE) else {
            continue;
        };
        sound.set_pitch(pitch);
        sound.play();
    }
}

struct Player {
    requests: Option<Sender<Request>>,
    problems: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    fn start(folder: PathBuf) -> std::io::Result<Self> {
        Self::with(move |requests, problems| play_all(&folder, requests, problems))
    }

    fn with(
        work: impl FnOnce(&Receiver<Request>, &Sender<String>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, received) = channel();
        let (sender, problems) = channel();
        let thread = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || work(&received, &sender))?;
        Ok(Self {
            requests: Some(requests),
            problems,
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
                .problems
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
}

impl Sounds {
    pub fn new(resources: &Resources) -> Self {
        Self {
            folder: resources.path(FOLDER),
            player: None,
            has_failed: false,
            cooldowns: Cooldowns::default(),
        }
    }

    /// Returns a problem with the device or the files for the user. Each problem comes only one time.
    pub fn play(&mut self, window: &RaylibHandle, cues: &[Cue]) -> Option<String> {
        if !cues.is_empty() && self.player.is_none() && !self.has_failed {
            match Player::start(self.folder.clone()) {
                Ok(player) => self.player = Some(player),
                Err(error) => {
                    self.has_failed = true;
                    return Some(format!("Could not start the sounds: {error}"));
                }
            }
        }
        let player = self.player.as_ref()?;
        let at = Instant::now();
        for cue in cues {
            if self.cooldowns.start(*cue, at) {
                let jitter: i32 = window.get_random_value(-PITCH_JITTER..=PITCH_JITTER);
                let pitch = 1.0 + jitter as f32 / PITCH_UNIT;
                let request = Request {
                    cue: *cue,
                    pitch,
                    at,
                };
                // Without a device the player has ended. The user has its text.
                let _ = player.requests.as_ref()?.send(request);
            }
        }
        player.problems.try_recv().ok()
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
        let mut player = Player::with(move |requests, problems| {
            while requests.recv().is_ok() {}
            problems.send("A late problem.".to_owned()).unwrap();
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
}
