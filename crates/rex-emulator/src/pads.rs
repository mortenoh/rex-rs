//! Game controllers. The first one connected is player 1.

use gilrs::{Axis, Button as On, Gamepad, Gilrs};

use crate::Button;

pub const UP: u16 = 1;
pub const DOWN: u16 = 1 << 1;
pub const LEFT: u16 = 1 << 2;
pub const RIGHT: u16 = 1 << 3;
/// The four face buttons by position: cross, circle, square and triangle on a
/// PlayStation controller.
pub const SOUTH: u16 = 1 << 4;
pub const EAST: u16 = 1 << 5;
const WEST: u16 = 1 << 6;
const NORTH: u16 = 1 << 7;
pub const L: u16 = 1 << 8;
pub const R: u16 = 1 << 9;
const SELECT: u16 = 1 << 10;
pub const START: u16 = 1 << 11;
/// The PS or Xbox button.
pub const HOME: u16 = 1 << 12;

const ALL: [(On, u16); 15] = [
    (On::DPadUp, UP),
    (On::DPadDown, DOWN),
    (On::DPadLeft, LEFT),
    (On::DPadRight, RIGHT),
    (On::South, SOUTH),
    (On::East, EAST),
    (On::West, WEST),
    (On::North, NORTH),
    (On::LeftTrigger, L),
    (On::LeftTrigger2, L),
    (On::RightTrigger, R),
    (On::RightTrigger2, R),
    (On::Select, SELECT),
    (On::Start, START),
    (On::Mode, HOME),
];

/// How far the stick must move to count as a D-pad press.
const FAR: f32 = 0.5;

pub struct Pads {
    gilrs: Option<Gilrs>,
}

/// The state of the simulated controllers in tests, if there are any.
#[cfg(test)]
pub static MADE_UP: std::sync::Mutex<Option<[u16; 2]>> = std::sync::Mutex::new(None);

/// Tests ignore the controllers connected to this machine.
fn made_up() -> Option<Option<[u16; 2]>> {
    #[cfg(test)]
    return Some(*MADE_UP.lock().unwrap());
    #[cfg(not(test))]
    None
}

impl Pads {
    pub fn open() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
        }
    }

    /// The buttons currently held on the first two controllers.
    pub fn held(&mut self) -> [u16; 2] {
        if let Some(pads) = made_up() {
            return pads.unwrap_or_default();
        }
        let mut held = [0; 2];
        if let Some(gilrs) = &mut self.gilrs {
            while gilrs.next_event().is_some() {}
            for (held, (_, pad)) in held.iter_mut().zip(gilrs.gamepads()) {
                *held = look(&pad);
            }
        }
        held
    }

    pub fn names(&self) -> Vec<String> {
        if let Some(pads) = made_up() {
            return pads.iter().map(|_| "Made-up Pad".into()).collect();
        }
        let all = self.gilrs.iter().flat_map(|g| g.gamepads());
        all.map(|(_, pad)| pad.name().to_owned()).collect()
    }
}

fn look(pad: &Gamepad<'_>) -> u16 {
    let buttons = ALL.iter().filter(|(on, _)| pad.is_pressed(*on));
    let stick = stick(pad.value(Axis::LeftStickX), pad.value(Axis::LeftStickY));
    buttons.fold(stick, |all, (_, bit)| all | bit)
}

/// Positive is up.
fn stick(x: f32, y: f32) -> u16 {
    [
        (y > FAR, UP),
        (y < -FAR, DOWN),
        (x < -FAR, LEFT),
        (x > FAR, RIGHT),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .fold(0, |all, (_, bit)| all | bit)
}

pub fn names_of(held: u16) -> Vec<&'static str> {
    const NAMES: [&str; 13] = [
        "up", "down", "left", "right", "south", "east", "west", "north", "l", "r", "select",
        "start", "home",
    ];
    let on = NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| held & (1 << i) != 0);
    on.map(|(_, name)| *name).collect()
}

/// Maps controller buttons to the console's buttons by position. Consoles with only A
/// and B get them on the bottom and left buttons, and again on the other two.
pub fn of_console(held: u16, buttons: &[Button]) -> u32 {
    let bit = |name: &str| buttons.iter().find(|b| b.name == name).map(|b| b.bit);
    let four = bit("y").is_some();
    let names = [
        (UP, "up"),
        (DOWN, "down"),
        (LEFT, "left"),
        (RIGHT, "right"),
        (SOUTH, if four { "b" } else { "a" }),
        (EAST, "a"),
        (WEST, if four { "y" } else { "b" }),
        (NORTH, if four { "x" } else { "b" }),
        (L, "l"),
        (R, "r"),
        (SELECT, "select"),
        (START, "start"),
    ];
    names
        .iter()
        .filter(|(on, _)| held & on != 0)
        .filter_map(|(_, name)| bit(name))
        .fold(0, |all, b| all | b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn on(name: &'static str, bit: u32) -> Button {
        Button {
            name,
            bit,
            keys: &[],
        }
    }

    #[test]
    fn buttons_are_where_they_are_on_the_console() {
        let nes = [on("a", 1), on("b", 2), on("start", 8), on("left", 16)];
        assert_eq!(of_console(SOUTH, &nes), 1);
        assert_eq!(of_console(WEST | START, &nes), 2 | 8);
        assert_eq!(of_console(LEFT | L | HOME, &nes), 16);
        let snes = [on("a", 1), on("b", 2), on("x", 4), on("y", 8), on("l", 16)];
        assert_eq!(of_console(SOUTH, &snes), 2);
        assert_eq!(of_console(EAST | NORTH, &snes), 1 | 4);
        assert_eq!(of_console(WEST | L, &snes), 8 | 16);
    }

    #[test]
    fn each_button_has_its_name() {
        assert_eq!(names_of(UP | SOUTH | HOME), ["up", "south", "home"]);
        assert_eq!(names_of(L | START), ["l", "start"]);
    }

    #[test]
    fn a_stick_at_rest_is_nothing() {
        assert_eq!(stick(0.1, -0.2), 0);
        assert_eq!(stick(-0.9, 0.7), LEFT | UP);
        assert_eq!(stick(0.6, -1.0), RIGHT | DOWN);
    }
}
