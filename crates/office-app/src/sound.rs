//! Play the sounds of the office.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use office_core::resources::Resources;
use office_sim::cues::Cue;
use raylib::prelude::{RaylibAudio, RaylibHandle, Sound};

const FOLDER: &str = "assets/office/sfx";
const EXTENSION: &str = "wav";
const VOLUME: f32 = 0.49;
/// Up and down, in parts of `PITCH_UNIT`.
const PITCH_JITTER: i32 = 40;
const PITCH_UNIT: f32 = 1000.0;

/// The audio device. It opens for the first floor with sounds.
#[derive(Default)]
pub struct Device(OnceCell<Result<RaylibAudio, String>>);

impl Device {
    fn open(&self) -> Result<&RaylibAudio, String> {
        let audio = self.0.get_or_init(|| {
            RaylibAudio::init_audio_device().map_err(|error| {
                format!("Could not open the audio device. There are no sounds. {error}")
            })
        });
        audio.as_ref().map_err(Clone::clone)
    }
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

pub struct Sounds<'a> {
    device: &'a Device,
    folder: std::path::PathBuf,
    /// `None` until the first floor with sounds.
    loaded: Option<HashMap<Cue, Sound<'a>>>,
    cooldowns: Cooldowns,
}

impl<'a> Sounds<'a> {
    pub fn new(device: &'a Device, resources: &Resources) -> Self {
        Self {
            device,
            folder: resources.path(FOLDER),
            loaded: None,
            cooldowns: Cooldowns::default(),
        }
    }

    /// Returns the sounds that work, and a text for the user if some do not work.
    fn load(&self) -> (HashMap<Cue, Sound<'a>>, Option<String>) {
        let device = match self.device.open() {
            Ok(device) => device,
            Err(error) => return (HashMap::new(), Some(error)),
        };
        device.set_master_volume(VOLUME);
        let mut sounds = HashMap::new();
        let mut errors = Vec::new();
        for cue in Cue::ALL {
            let path = self.folder.join(cue.file()).with_extension(EXTENSION);
            match device.new_sound(&path.to_string_lossy()) {
                Ok(sound) => {
                    sounds.insert(*cue, sound);
                }
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
        (sounds, missing_files(&errors))
    }

    /// Returns a problem with the device or the files for the user. It comes only one time.
    pub fn play(&mut self, window: &RaylibHandle, cues: &[Cue]) -> Option<String> {
        if cues.is_empty() {
            return None;
        }
        let mut problem = None;
        if self.loaded.is_none() {
            let (sounds, error) = self.load();
            self.loaded = Some(sounds);
            problem = error;
        }
        let now = Instant::now();
        for cue in cues {
            let sound = self.loaded.as_ref().and_then(|sounds| sounds.get(cue));
            let Some(sound) = sound.filter(|_| self.cooldowns.start(*cue, now)) else {
                continue;
            };
            let jitter: i32 = window.get_random_value(-PITCH_JITTER..=PITCH_JITTER);
            sound.set_pitch(1.0 + jitter as f32 / PITCH_UNIT);
            sound.play();
        }
        problem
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
