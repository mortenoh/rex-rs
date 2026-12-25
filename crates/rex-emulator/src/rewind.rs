//! Remembers the last minutes of a game, to go back in time.
//!
//! Most of a console's memory stays the same from one frame to the next. Only the first
//! state is kept as a whole, and for the others what has changed.

use std::collections::VecDeque;

use rex_state::{State, note, recall};

/// The frames between two states. Going back one state per frame doubles the speed.
pub const EVERY: u32 = 2;
/// The most memory to use for one game.
const MOST_BYTES: usize = 64 << 20;
const MOST_STATES: usize = 5 * 60 * 30;

/// How to get from a state to the one before.
enum Step {
    /// Differences in eight bytes at a time: how many are the same, how many are not, and
    /// the latter. The odd bytes at the end follow.
    Changes(Vec<u8>),
    /// The whole state, if it has another length.
    Whole(Vec<u8>),
}

impl Step {
    fn len(&self) -> usize {
        match self {
            Self::Changes(bytes) | Self::Whole(bytes) => bytes.len(),
        }
    }
}

#[derive(Default)]
pub struct Rewind {
    /// The latest state, and the steps back from there. The last one is the first to take.
    latest: Vec<u8>,
    steps: VecDeque<Step>,
    bytes: usize,
    next: Vec<u8>,
    frames: u32,
}

/// The differences between two states of the same length.
fn changes(a: &[u8], b: &[u8]) -> Vec<u8> {
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut out = Vec::new();
    let mut at = 0;
    while at < a.len() {
        let same = a[at..].iter().zip(&b[at..]).take_while(|(a, b)| a == b);
        let from = at + same.count();
        let other = a[from..].iter().zip(&b[from..]).take_while(|(a, b)| a != b);
        let to = from + other.count();
        for count in [from - at, to - from] {
            out.extend((count as u32).to_le_bytes());
        }
        for (a, b) in a[from..to].iter().zip(&b[from..to]) {
            out.extend((u64::from_le_bytes(*a) ^ u64::from_le_bytes(*b)).to_le_bytes());
        }
        at = to;
    }
    out.extend(a_rest.iter().zip(b_rest).map(|(a, b)| a ^ b));
    out
}

/// Turns one of the two states into the other.
fn change(state: &mut [u8], mut changes: &[u8]) {
    let (words, rest) = state.as_chunks_mut::<8>();
    let mut at = 0;
    while at < words.len() {
        let (counts, later) = changes.split_at(8);
        let [same, other] = [0, 4].map(|i| {
            let count = [counts[i], counts[i + 1], counts[i + 2], counts[i + 3]];
            u32::from_le_bytes(count) as usize
        });
        let (now, later) = later.split_at(other * 8);
        at += same;
        for (word, by) in words[at..].iter_mut().zip(now.as_chunks::<8>().0) {
            *word = (u64::from_le_bytes(*word) ^ u64::from_le_bytes(*by)).to_le_bytes();
        }
        at += other;
        changes = later;
    }
    for (byte, by) in rest.iter_mut().zip(changes) {
        *byte ^= by;
    }
}

impl Rewind {
    /// Call this after every frame.
    pub fn remember(&mut self, console: &mut dyn State) {
        self.frames += 1;
        if self.frames < EVERY {
            return;
        }
        self.frames = 0;
        note(console, &mut self.next);
        if !self.latest.is_empty() {
            let step = if self.next.len() == self.latest.len() {
                Step::Changes(changes(&self.latest, &self.next))
            } else {
                Step::Whole(self.latest.clone())
            };
            self.bytes += step.len();
            self.steps.push_back(step);
        }
        std::mem::swap(&mut self.latest, &mut self.next);
        while self.bytes > MOST_BYTES || self.steps.len() > MOST_STATES {
            let Some(step) = self.steps.pop_front() else {
                break;
            };
            self.bytes -= step.len();
        }
    }

    /// Goes back this many states, or as far as possible, and returns how many it were.
    pub fn back(&mut self, console: &mut dyn State, states: usize) -> usize {
        let mut done = 0;
        while done < states
            && let Some(step) = self.steps.pop_back()
        {
            self.bytes -= step.len();
            match step {
                Step::Changes(changes) => change(&mut self.latest, &changes),
                Step::Whole(state) => self.latest = state,
            }
            done += 1;
        }
        self.frames = 0;
        if !self.latest.is_empty() {
            let fits = recall(console, &self.latest);
            debug_assert!(fits, "the state comes from the same console");
        }
        done
    }

    /// The number of states and the memory they take.
    pub fn size(&self) -> (usize, usize) {
        (self.steps.len(), self.bytes + self.latest.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Toy {
        ram: Vec<u8>,
        clock: u64,
    }
    rex_state::state!(Toy { ram, clock });

    impl Toy {
        fn step(&mut self) {
            self.clock += 1;
            let len = self.ram.len();
            for i in 0..5 {
                self.ram[(self.clock as usize * 97 + i * 1003) % len] ^= self.clock as u8 | 1;
            }
            // Some states get longer.
            if self.clock.is_multiple_of(50) {
                self.ram.push(3);
            }
        }
    }

    #[test]
    fn goes_back_through_exactly_the_same_states() {
        let mut toy = Toy {
            ram: vec![9; 5001],
            clock: 0,
        };
        let mut rewind = Rewind::default();
        let mut seen = Vec::new();
        for _ in 0..400 {
            for _ in 0..EVERY {
                toy.step();
                rewind.remember(&mut toy);
            }
            seen.push(toy.clone());
        }
        let (states, bytes) = rewind.size();
        assert_eq!(states, 399);
        assert!(bytes < 200_000, "{bytes}");
        seen.pop();
        for _ in 0..150 {
            assert_eq!(rewind.back(&mut toy, 1), 1);
            assert_eq!(Some(&toy), seen.pop().as_ref());
        }
        // The game goes on from there, and back again further than before.
        for _ in 0..20 * EVERY {
            toy.step();
            rewind.remember(&mut toy);
        }
        assert_eq!(rewind.back(&mut toy, 25), 25);
        assert_eq!(toy, seen[seen.len() - 5]);
        assert_eq!(rewind.back(&mut toy, 10_000), 244);
        assert_eq!(toy, seen[0]);
        assert_eq!(rewind.back(&mut toy, 1), 0);
        assert_eq!(toy, seen[0]);
    }
}
