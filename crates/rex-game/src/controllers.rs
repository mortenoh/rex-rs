use std::time::Duration;

use crate::{Pad, Pads};

/// A held button starts repeating after this many looks, then on every fourth.
const REPEAT: u32 = 24;
/// How often a menu should look, with and without a controller.
const OFTEN: Duration = Duration::from_millis(16);
const SELDOM: Duration = Duration::from_millis(100);

/// The controllers of the first two players, with a memory of the last look.
#[derive(Default)]
pub struct Controllers {
    /// Opened when needed, because it asks the system for access to input devices.
    pads: Option<Pads>,
    now: [Pad; 2],
    new: [u16; 2],
    /// How many looks the current state has lasted.
    looks: u32,
    /// Every button pressed so far.
    seen: u16,
    /// Buttons that are ignored until released.
    ignored: [u16; 2],
}

impl Controllers {
    pub fn open(&mut self) {
        self.pads.get_or_insert_with(Pads::open);
    }

    pub fn is_open(&self) -> bool {
        self.pads.is_some()
    }

    /// Reads the controllers, or treats them as untouched if `active` is false. Only the
    /// focused pane should react to them.
    pub fn look(&mut self, active: bool) {
        let now = match &mut self.pads {
            Some(pads) if active => pads.look(),
            _ => Default::default(),
        };
        let buttons = now.map(|p| p.with_stick());
        let before = self.now.map(|p| p.with_stick());
        for i in 0..2 {
            self.new[i] = buttons[i] & !before[i];
            self.ignored[i] &= buttons[i];
            self.seen |= buttons[i];
        }
        self.looks = if buttons == before { self.looks + 1 } else { 0 };
        self.now = now;
    }

    /// The state of a player's controller, without ignored buttons.
    pub fn pad(&self, player: usize) -> Pad {
        let mut pad = self.now[player];
        pad.buttons &= !self.ignored[player];
        pad
    }

    /// The buttons a player holds. The left stick counts as the D-pad.
    pub fn buttons(&self, player: usize) -> u16 {
        self.now[player].with_stick() & !self.ignored[player]
    }

    /// The buttons that either player has pressed since the look before.
    pub fn pressed(&self) -> u16 {
        self.new[0] | self.new[1]
    }

    /// Like [`pressed`](Self::pressed), but a button that stays down repeats. For moving
    /// through a list.
    pub fn repeated(&self) -> u16 {
        if self.looks >= REPEAT && self.looks.is_multiple_of(4) {
            self.now[0].with_stick() | self.now[1].with_stick()
        } else {
            self.pressed()
        }
    }

    /// Ignores all held buttons until they are released, so that the press that starts a
    /// game does not reach the game.
    pub fn ignore_held(&mut self) {
        self.ignored = self.now.map(|p| p.with_stick());
    }

    /// How long a menu can wait until the next look.
    pub fn wait(&self) -> Duration {
        if self.names().is_empty() {
            SELDOM
        } else {
            OFTEN
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.pads.as_ref().map(Pads::names).unwrap_or_default()
    }

    /// Every button that was pressed since the pane was opened.
    pub fn seen(&self) -> u16 {
        self.seen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pads::{DOWN, SOUTH, simulate};

    #[test]
    fn tells_new_and_repeated_and_ignored_buttons() {
        let hold = |buttons| {
            let pad = Pad {
                buttons,
                ..Pad::default()
            };
            simulate(Some([pad, Pad::default()]));
        };
        let mut all = Controllers::default();
        all.open();
        hold(DOWN);
        all.look(true);
        assert_eq!((all.pressed(), all.buttons(0)), (DOWN, DOWN));
        all.look(true);
        assert_eq!((all.pressed(), all.buttons(0)), (0, DOWN));
        let repeats = (0..40).filter(|_| {
            all.look(true);
            all.repeated() == DOWN
        });
        assert_eq!(repeats.count(), 5);
        all.ignore_held();
        hold(DOWN | SOUTH);
        all.look(true);
        assert_eq!(all.buttons(0), SOUTH);
        hold(0);
        all.look(true);
        hold(DOWN);
        all.look(true);
        assert_eq!(all.buttons(0), DOWN);
        all.look(false);
        assert_eq!(all.buttons(0), 0);
        assert_eq!(all.seen(), DOWN | SOUTH);
        simulate(None);
    }
}
