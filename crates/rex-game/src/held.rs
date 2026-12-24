use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

use rex_block::Key;

/// How long a key counts as held if the client does not report key releases.
const HOLD: Duration = Duration::from_millis(200);
/// Games look at their buttons once per frame, so a very short press is extended to
/// this number of frames.
const LEAST: u32 = 3;

struct Since {
    /// The number of frames in which the game has seen this button.
    frames: u32,
    until: Option<Instant>,
}

/// The buttons held on the keyboard. `B` is the game's own type for a button.
pub struct Held<B> {
    all: HashMap<B, Since>,
    /// Whether the client reports key releases.
    releases: bool,
}

impl<B> Default for Held<B> {
    fn default() -> Self {
        Self {
            all: HashMap::new(),
            releases: false,
        }
    }
}

impl<B: Copy + Eq + Hash> Held<B> {
    /// Notes whether the client reports releases. Call this for every key, also those
    /// that are no buttons.
    pub fn notice(&mut self, key: &Key) {
        self.releases |= key.action == "release";
    }

    /// Whether the client has reported a key release so far.
    pub fn has_releases(&self) -> bool {
        self.releases
    }

    /// Presses or releases a button, depending on the action of the key.
    pub fn key(&mut self, key: &Key, button: B) {
        self.set(button, key.is_down());
    }

    pub fn set(&mut self, button: B, down: bool) {
        let now = Instant::now();
        if down {
            let until = (!self.releases).then(|| now + HOLD);
            let since = self.all.entry(button);
            since.or_insert(Since { frames: 0, until }).until = until;
        } else if let Some(since) = self.all.get_mut(&button) {
            since.until = Some(now);
        }
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }

    /// The buttons held in the next frame. Call this once per frame.
    pub fn frame(&mut self) -> impl Iterator<Item = B> {
        let now = Instant::now();
        self.all
            .retain(|_, s| s.frames < LEAST || s.until.is_none_or(|t| t > now));
        self.all.iter_mut().map(|(button, since)| {
            since.frames += 1;
            *button
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(action: &str) -> Key {
        Key {
            action: action.into(),
            ..Key::default()
        }
    }

    #[test]
    fn a_short_press_lasts_three_frames() {
        let mut held = Held::default();
        held.notice(&key("release"));
        held.key(&key("press"), 'a');
        held.key(&key("release"), 'a');
        let frames: Vec<_> = (0..5).map(|_| held.frame().count()).collect();
        assert_eq!(frames, [1, 1, 1, 0, 0]);
    }

    #[test]
    fn a_key_is_held_until_its_release() {
        let mut held = Held::default();
        held.notice(&key("release"));
        held.key(&key("press"), 'a');
        std::thread::sleep(HOLD + Duration::from_millis(20));
        assert!((0..10).all(|_| held.frame().eq(['a'])));
        held.key(&key("release"), 'a');
        assert_eq!(held.frame().count(), 0);
    }

    #[test]
    fn without_releases_a_key_is_let_go_after_a_while() {
        let mut held = Held::default();
        held.key(&key("press"), 'a');
        assert!((0..10).all(|_| held.frame().eq(['a'])));
        std::thread::sleep(HOLD + Duration::from_millis(20));
        assert_eq!(held.frame().count(), 0);
    }
}
