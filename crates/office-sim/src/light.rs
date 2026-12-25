//! The light of the room and the hands of the clock. Times are seconds after midnight.

const MINUTE: u32 = 60;
const HOUR: u32 = 60 * MINUTE;
pub const DAY_SECONDS: u32 = 24 * HOUR;
/// The time to change from one look to the next.
const FADE_SECONDS: u32 = 90 * MINUTE;

/// The frames of the window sheet, in the order of the day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Morning,
    Day,
    Evening,
    Night,
}

struct LookData {
    look: Look,
    start: u32,
    tint: [u8; 3],
    lamps: u8,
}

const LOOKS: [LookData; 4] = [
    LookData {
        look: Look::Morning,
        start: 6 * HOUR,
        tint: [255, 240, 226],
        lamps: 0,
    },
    LookData {
        look: Look::Day,
        start: 9 * HOUR,
        tint: [255; 3],
        lamps: 0,
    },
    LookData {
        look: Look::Evening,
        start: 17 * HOUR,
        tint: [238, 200, 186],
        lamps: 255,
    },
    LookData {
        look: Look::Night,
        start: 21 * HOUR,
        tint: [118, 118, 162],
        lamps: 255,
    },
];

impl Look {
    /// The frame of the window sheet.
    pub const fn frame(self) -> i32 {
        self as i32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub from: Look,
    pub to: Look,
    /// From 0 to 1, how much of the new look shows.
    pub fade: f32,
    /// The colors of the room are multiplied by this. White by day.
    pub tint: [u8; 3],
    /// 0 is off, 255 is on.
    pub lamps: u8,
}

fn mix(from: u8, to: u8, fade: f32) -> u8 {
    (f32::from(from) + (f32::from(to) - f32::from(from)) * fade + 0.5) as u8
}

pub fn light_at(seconds: u32) -> Light {
    let night = LOOKS.len() - 1;
    // Also after midnight it is still night.
    let now = LOOKS
        .iter()
        .rposition(|look| seconds >= look.start)
        .unwrap_or(night);
    let to = &LOOKS[now];
    let from = &LOOKS[(now + night) % LOOKS.len()];
    let since = (seconds + DAY_SECONDS - to.start) % DAY_SECONDS;
    let fade = (since as f32 / FADE_SECONDS as f32).min(1.0);
    Light {
        from: from.look,
        to: to.look,
        fade,
        tint: std::array::from_fn(|i| mix(from.tint[i], to.tint[i], fade)),
        lamps: mix(from.lamps, to.lamps, fade),
    }
}

/// Degrees clockwise from 12. The hands move one time in each minute.
pub fn hour_angle(seconds: u32) -> f32 {
    (seconds / MINUTE % (12 * 60)) as f32 * 0.5
}

pub fn minute_angle(seconds: u32) -> f32 {
    (seconds / MINUTE % 60) as f32 * 6.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(hour: u32, minute: u32) -> u32 {
        hour * HOUR + minute * MINUTE
    }

    #[test]
    fn each_look_fades_in() {
        const MORNING: [u8; 3] = [255, 240, 226];
        const EVENING: [u8; 3] = [238, 200, 186];
        const NIGHT: [u8; 3] = [118, 118, 162];
        const WHITE: [u8; 3] = [255; 3];
        use Look::{Day, Evening, Morning, Night};
        for (seconds, from, to, fade, tint, lamps) in [
            (at(6, 0), Night, Morning, 0.0, NIGHT, 255),
            (at(6, 45), Night, Morning, 0.5, [187, 179, 194], 128),
            (at(7, 30), Night, Morning, 1.0, MORNING, 0),
            (at(9, 0), Morning, Day, 0.0, MORNING, 0),
            (at(9, 45), Morning, Day, 0.5, [255, 248, 241], 0),
            (at(10, 30), Morning, Day, 1.0, WHITE, 0),
            (at(17, 0), Day, Evening, 0.0, WHITE, 0),
            (at(17, 45), Day, Evening, 0.5, [247, 228, 221], 128),
            (at(18, 30), Day, Evening, 1.0, EVENING, 255),
            (at(21, 0), Evening, Night, 0.0, EVENING, 255),
            (at(21, 45), Evening, Night, 0.5, [178, 159, 174], 255),
            (at(22, 30), Evening, Night, 1.0, NIGHT, 255),
            (DAY_SECONDS - 1, Evening, Night, 1.0, NIGHT, 255),
            (0, Evening, Night, 1.0, NIGHT, 255),
            (at(6, 0) - 1, Evening, Night, 1.0, NIGHT, 255),
        ] {
            let light = light_at(seconds);
            assert_eq!((light.from, light.to), (from, to), "{seconds}");
            assert!((light.fade - fade).abs() < 0.001, "{seconds}");
            assert_eq!((light.tint, light.lamps), (tint, lamps), "{seconds}");
        }
    }

    #[test]
    fn the_light_never_jumps() {
        let mut last = light_at(DAY_SECONDS - 1);
        for second in 0..DAY_SECONDS {
            let light = light_at(second);
            for i in 0..3 {
                assert!(light.tint[i].abs_diff(last.tint[i]) <= 1, "{second}");
            }
            assert!(light.lamps.abs_diff(last.lamps) <= 1, "{second}");
            assert!((0.0..=1.0).contains(&light.fade));
            last = light;
        }
    }

    #[test]
    fn the_hands_show_the_minute() {
        for (seconds, hour, minute) in [
            (at(0, 0), 0.0, 0.0),
            (at(3, 0), 90.0, 0.0),
            (at(6, 30), 195.0, 180.0),
            (at(12, 0), 0.0, 0.0),
            (at(15, 0), 90.0, 0.0),
            (at(23, 59), 359.5, 354.0),
            (at(23, 59) + 59, 359.5, 354.0),
        ] {
            assert!((hour_angle(seconds) - hour).abs() < 0.001);
            assert!((minute_angle(seconds) - minute).abs() < 0.001);
        }
    }
}
