//! The doors of the elevator.

/// The time that the doors need to open or to close.
const SLIDE_SECONDS: f32 = 0.35;
/// The doors stay open for this time after the last call.
const HOLD_SECONDS: f32 = 1.0;
/// Closed, two steps between, and open.
pub const DOOR_FRAMES: u8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Elevator {
    /// From 0 to 1, how far the doors are open.
    gap: f32,
    hold: f32,
}

impl Elevator {
    /// Open the doors, or keep them open.
    pub fn call(&mut self) {
        self.hold = HOLD_SECONDS;
    }

    pub fn update(&mut self, seconds: f32) {
        let step = seconds / SLIDE_SECONDS;
        if self.hold <= 0.0 {
            self.gap = (self.gap - step).max(0.0);
        } else if self.gap < 1.0 {
            self.gap = (self.gap + step).min(1.0);
        } else {
            self.hold -= seconds;
        }
    }

    pub fn is_open(&self) -> bool {
        self.gap >= 1.0
    }

    /// The doors open or are open. They do not close.
    pub fn is_called(&self) -> bool {
        self.hold > 0.0
    }

    pub fn is_moving(&self) -> bool {
        self.is_called() || self.gap > 0.0
    }

    /// The frame of the image, from closed to open.
    pub fn frame(&self) -> u8 {
        (self.gap * f32::from(DOOR_FRAMES - 1)).round() as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn frames(elevator: &mut Elevator, seconds: f32) -> Vec<u8> {
        let mut seen = vec![elevator.frame()];
        for _ in 0..(seconds / FRAME) as usize {
            elevator.update(FRAME);
            if seen.last() != Some(&elevator.frame()) {
                seen.push(elevator.frame());
            }
        }
        seen
    }

    #[test]
    fn a_call_opens_the_doors_and_they_close_again() {
        let mut elevator = Elevator::default();
        assert_eq!(frames(&mut elevator, 1.0), [0]);
        elevator.call();
        assert!(elevator.is_called() && !elevator.is_open());
        assert_eq!(frames(&mut elevator, 0.5), [0, 1, 2, 3]);
        assert!(elevator.is_open());
        assert_eq!(frames(&mut elevator, 2.0), [3, 2, 1, 0]);
        assert!(!elevator.is_moving());
    }

    #[test]
    fn more_calls_keep_the_doors_open() {
        let mut elevator = Elevator::default();
        for _ in 0..600 {
            elevator.call();
            elevator.update(FRAME);
        }
        assert_eq!(elevator.frame(), DOOR_FRAMES - 1);
    }
}
