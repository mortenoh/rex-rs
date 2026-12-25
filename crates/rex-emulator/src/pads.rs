//! Which controller button is which button of the console.

use rex_game::pads::{DOWN, EAST, L, LEFT, NORTH, R, R2, RIGHT, SELECT, SOUTH, START, UP, WEST};

use crate::Button;

/// Maps controller buttons to the console's buttons by position. Consoles with only A
/// and B get them on the bottom and left buttons, and again on the other two. The left
/// trigger is not among them, because it rewinds the game.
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
        (R | R2, "r"),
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
    use rex_game::pads::HOME;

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
        assert_eq!(of_console(L, &snes), 16);
        assert_eq!(of_console(rex_game::pads::L2, &snes), 0, "it rewinds");
    }
}
