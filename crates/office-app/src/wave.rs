//! The length and the loudness of a sound file. It needs no audio device.

use std::fs::File;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CODEC_TYPE_MP3, CODEC_TYPE_PCM_F32LE, CODEC_TYPE_PCM_S16LE, CODEC_TYPE_PCM_S24LE,
    CODEC_TYPE_PCM_S32LE, CODEC_TYPE_VORBIS, CodecType, DecoderOptions,
};
use symphonia::core::errors::Error;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::probe::Hint;

const BAD_SOUND: &str = "Could not decode sound.";
const BAD_FORMAT: &str = "No preview available for this sound format.";
/// The formats that the player of Raylib can play too. It has no 8-bit WAV.
const FORMATS: [(&str, &[CodecType]); 3] = [
    (
        "wav",
        &[
            CODEC_TYPE_PCM_S16LE,
            CODEC_TYPE_PCM_S24LE,
            CODEC_TYPE_PCM_S32LE,
            CODEC_TYPE_PCM_F32LE,
        ],
    ),
    ("ogg", &[CODEC_TYPE_VORBIS]),
    ("mp3", &[CODEC_TYPE_MP3]),
];
/// The length is known only at the end. Two parts become one when there are too many.
const MAX_PARTS: usize = 2048;
const FIRST_PART: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Wave {
    pub seconds: f32,
    /// Samples of one channel in a second.
    pub rate: u32,
    pub channels: usize,
    /// The loudness of parts with the same length, from 0 to 1. The loudest part is 1.
    parts: Vec<f32>,
}

impl Wave {
    /// Decode all of a file. It is slow, so do not call it in the thread of the window.
    pub fn read(file: File, extension: &str) -> Result<Self, &'static str> {
        let known = FORMATS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(extension));
        let (name, codecs) = known.ok_or(BAD_FORMAT)?;
        let mut hint = Hint::new();
        hint.with_extension(name);
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let probed = symphonia::default::get_probe()
            .format(&hint, source, &Default::default(), &Default::default())
            .map_err(|_| BAD_SOUND)?;
        let mut format = probed.format;
        let track = format.default_track().ok_or(BAD_SOUND)?;
        let id = track.id;
        if !codecs.contains(&track.codec_params.codec) {
            return Err(BAD_FORMAT);
        }
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|_| BAD_SOUND)?;

        let (mut rate, mut channels, mut frames) = (0, 0, 0);
        let mut loudness = Loudness::new();
        // A file without its end has an error here. The start of it is still a sound.
        while let Ok(packet) = format.next_packet() {
            if packet.track_id() != id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(Error::DecodeError(_)) => continue,
                Err(_) => break,
            };
            let spec = *decoded.spec();
            (rate, channels) = (spec.rate, spec.channels.count());
            frames += decoded.frames();
            let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            samples.copy_interleaved_ref(decoded);
            for frame in samples.samples().chunks_exact(channels.max(1)) {
                loudness.add(frame.iter().fold(0.0, |high, value| value.abs().max(high)));
            }
        }
        if frames == 0 || rate == 0 {
            return Err(BAD_SOUND);
        }
        Ok(Self {
            seconds: (frames as f64 / f64::from(rate)) as f32,
            rate,
            channels,
            parts: loudness.finish(),
        })
    }

    /// The loudness of one of `count` bars.
    pub fn bar(&self, index: usize, count: usize) -> f32 {
        let place = |index: usize| index * self.parts.len() / count.max(1);
        let first = place(index).min(self.parts.len() - 1);
        let end = place(index + 1).clamp(first + 1, self.parts.len());
        self.parts[first..end].iter().copied().fold(0.0, f32::max)
    }
}

/// Collects the parts of a sound with an unknown length.
struct Loudness {
    parts: Vec<f32>,
    /// The frames of a full part.
    size: usize,
    /// The frames of the last part.
    filled: usize,
}

impl Loudness {
    fn new() -> Self {
        Self {
            parts: Vec::new(),
            size: FIRST_PART,
            filled: FIRST_PART,
        }
    }

    fn add(&mut self, value: f32) {
        if self.filled == self.size {
            if self.parts.len() == MAX_PARTS {
                self.parts = self
                    .parts
                    .chunks(2)
                    .map(|two| two.iter().copied().fold(0.0, f32::max))
                    .collect();
                self.size *= 2;
            }
            self.parts.push(0.0);
            self.filled = 0;
        }
        self.filled += 1;
        if let Some(last) = self.parts.last_mut() {
            *last = last.max(value);
        }
    }

    fn finish(mut self) -> Vec<f32> {
        let high = self.parts.iter().copied().fold(0.0, f32::max);
        if high > 0.0 {
            for part in &mut self.parts {
                *part /= high;
            }
        }
        self.parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Result<Wave, &'static str> {
        let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
        let extension = path.rsplit('.').next().unwrap();
        Wave::read(File::open(&path).unwrap(), extension)
    }

    #[test]
    fn each_format_has_its_length_and_its_channels() {
        let stamp = read("../../assets/office/sfx/work_stamp.wav").unwrap();
        assert_eq!((stamp.rate, stamp.channels), (44_100, 1));
        assert!((stamp.seconds - 0.17).abs() < 0.001, "{}", stamp.seconds);
        for name in ["tone.ogg", "tone.mp3"] {
            let tone = read(&format!("tests/fixtures/{name}")).unwrap();
            assert_eq!((tone.rate, tone.channels), (22_050, 2), "{name}");
            // MP3 adds some silence.
            assert!((0.49..0.62).contains(&tone.seconds), "{}", tone.seconds);
        }
    }

    #[test]
    fn a_sound_that_cannot_play_gives_a_reason() {
        assert_eq!(read("tests/fixtures/8-bit.wav"), Err(BAD_FORMAT));
        assert_eq!(read("Cargo.toml"), Err(BAD_FORMAT));
        // The name is wrong.
        let ogg = || {
            File::open(format!(
                "{}/tests/fixtures/tone.ogg",
                env!("CARGO_MANIFEST_DIR")
            ))
        };
        assert_eq!(Wave::read(ogg().unwrap(), "mp3"), Err(BAD_FORMAT));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.wav");
        for bytes in [&b""[..], b"no sound"] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(
                Wave::read(File::open(&path).unwrap(), "wav"),
                Err(BAD_SOUND)
            );
        }
    }

    #[test]
    fn the_parts_of_a_long_sound_keep_the_loud_places() {
        let mut loudness = Loudness::new();
        let frames = 5 * MAX_PARTS * FIRST_PART;
        for i in 0..frames {
            loudness.add(if i == frames / 2 { 0.5 } else { 0.25 });
        }
        let parts = loudness.finish();
        assert!((MAX_PARTS / 2..=MAX_PARTS).contains(&parts.len()));
        let wave = Wave {
            seconds: 1.0,
            rate: 1,
            channels: 1,
            parts,
        };
        let bars: Vec<f32> = (0..9).map(|i| wave.bar(i, 9)).collect();
        assert_eq!(bars, [0.5, 0.5, 0.5, 0.5, 1.0, 0.5, 0.5, 0.5, 0.5]);
        // There can be more bars than parts.
        let last = 10 * MAX_PARTS;
        assert_eq!(wave.bar(last - 1, last), 0.5);
    }

    #[test]
    fn silence_has_no_loud_part() {
        let mut loudness = Loudness::new();
        loudness.add(0.0);
        assert_eq!(loudness.finish(), [0.0]);
    }
}
