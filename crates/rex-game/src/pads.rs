//! Game controllers. The first one connected belongs to player 1.

use std::sync::{Mutex, PoisonError};

use gilrs::{Axis, Button, Gamepad, Gilrs};

pub const UP: u16 = 1;
pub const DOWN: u16 = 1 << 1;
pub const LEFT: u16 = 1 << 2;
pub const RIGHT: u16 = 1 << 3;
/// The four face buttons by position: cross, circle, square and triangle on a
/// PlayStation controller.
pub const SOUTH: u16 = 1 << 4;
pub const EAST: u16 = 1 << 5;
pub const WEST: u16 = 1 << 6;
pub const NORTH: u16 = 1 << 7;
/// The shoulder buttons, and the triggers below them.
pub const L: u16 = 1 << 8;
pub const R: u16 = 1 << 9;
pub const SELECT: u16 = 1 << 10;
pub const START: u16 = 1 << 11;
/// The PS or Xbox button.
pub const HOME: u16 = 1 << 12;
pub const L2: u16 = 1 << 13;
pub const R2: u16 = 1 << 14;

const ALL: [(Button, u16, &str); 15] = [
    (Button::DPadUp, UP, "up"),
    (Button::DPadDown, DOWN, "down"),
    (Button::DPadLeft, LEFT, "left"),
    (Button::DPadRight, RIGHT, "right"),
    (Button::South, SOUTH, "south"),
    (Button::East, EAST, "east"),
    (Button::West, WEST, "west"),
    (Button::North, NORTH, "north"),
    (Button::LeftTrigger, L, "l"),
    (Button::RightTrigger, R, "r"),
    (Button::Select, SELECT, "select"),
    (Button::Start, START, "start"),
    (Button::Mode, HOME, "home"),
    (Button::LeftTrigger2, L2, "l2"),
    (Button::RightTrigger2, R2, "r2"),
];

/// How far the stick must move to count as a D-pad press.
const FAR: f32 = 0.5;

/// The state of one controller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pad {
    pub buttons: u16,
    /// The sticks, from -1 to 1. Positive is right and up.
    pub left: [f32; 2],
    pub right: [f32; 2],
}

impl Pad {
    /// The held buttons, where the left stick counts as the D-pad.
    pub fn with_stick(&self) -> u16 {
        let [x, y] = self.left;
        let stick = [
            (y > FAR, UP),
            (y < -FAR, DOWN),
            (x < -FAR, LEFT),
            (x > FAR, RIGHT),
        ];
        let on = stick.iter().filter(|(on, _)| *on);
        on.fold(self.buttons, |all, (_, bit)| all | bit)
    }
}

static SIMULATED: Mutex<Option<[Pad; 2]>> = Mutex::new(None);

/// Replaces the controllers of this machine by simulated ones, for tests. `None` returns
/// to the real ones.
pub fn simulate(pads: Option<[Pad; 2]>) {
    *SIMULATED.lock().unwrap_or_else(PoisonError::into_inner) = pads;
}

fn simulated() -> Option<[Pad; 2]> {
    *SIMULATED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Pads {
    /// `None` if the system does not support controllers.
    gilrs: Option<Gilrs>,
}

impl Pads {
    pub fn open() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
        }
    }

    /// The state of the first two controllers.
    pub fn look(&mut self) -> [Pad; 2] {
        if let Some(pads) = simulated() {
            return pads;
        }
        let mut all = [Pad::default(); 2];
        if let Some(gilrs) = &mut self.gilrs {
            while gilrs.next_event().is_some() {}
            for (to, (_, pad)) in all.iter_mut().zip(gilrs.gamepads()) {
                *to = read(&pad);
            }
        }
        all
    }

    pub fn names(&self) -> Vec<String> {
        if simulated().is_some() {
            return vec!["Simulated Pad".into()];
        }
        let all = self.gilrs.iter().flat_map(|g| g.gamepads());
        all.map(|(_, pad)| pad.name().to_owned()).collect()
    }
}

fn read(pad: &Gamepad<'_>) -> Pad {
    let on = ALL.iter().filter(|(button, ..)| pad.is_pressed(*button));
    let stick = |x, y| [pad.value(x), pad.value(y)];
    Pad {
        buttons: on.fold(0, |all, (_, bit, _)| all | bit),
        left: stick(Axis::LeftStickX, Axis::LeftStickY),
        right: stick(Axis::RightStickX, Axis::RightStickY),
    }
}

/// The names of the held buttons, such as `south` and `l2`.
pub fn names_of(held: u16) -> Vec<&'static str> {
    let on = ALL.iter().filter(|(_, bit, _)| held & bit != 0);
    on.map(|(.., name)| *name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_button_has_its_name() {
        assert_eq!(names_of(UP | SOUTH | HOME), ["up", "south", "home"]);
        assert_eq!(names_of(L | START | R2), ["l", "start", "r2"]);
    }

    #[test]
    fn the_stick_is_a_d_pad_when_moved_far() {
        let at = |x, y| {
            let pad = Pad {
                left: [x, y],
                ..Pad::default()
            };
            pad.with_stick()
        };
        assert_eq!(at(0.1, -0.2), 0);
        assert_eq!(at(-0.9, 0.7), LEFT | UP);
        assert_eq!(at(0.6, -1.0), RIGHT | DOWN);
    }
}
