use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// What to play after the last file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// The order in which files are played: as listed, or shuffled so that every file is
/// played once before any is played again.
#[derive(Default)]
pub struct Order {
    files: Vec<usize>,
}

impl Order {
    /// Starts with `first` when shuffled.
    pub fn new(count: usize, shuffled: bool, first: Option<usize>) -> Self {
        let mut files: Vec<_> = (0..count).collect();
        if shuffled {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let mut random = now.map_or(1, |t| t.as_nanos() as u64) | 1;
            for i in (1..count).rev() {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                files.swap(i, (random % (i as u64 + 1)) as usize);
            }
            if let Some(at) = first.and_then(|f| files.iter().position(|i| *i == f)) {
                files.swap(0, at);
            }
        }
        Self { files }
    }

    /// The file that is `by` places after this one. Goes around the end only if `around`.
    pub fn step(&self, from: usize, by: isize, around: bool) -> Option<usize> {
        let count = self.files.len() as isize;
        let at = self.files.iter().position(|i| *i == from)? as isize + by;
        let at = if around { at.rem_euclid(count) } else { at };
        self.files.get(usize::try_from(at).ok()?).copied()
    }

    /// The first file to play.
    pub fn first(&self) -> Option<usize> {
        self.files.first().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shuffled_order_has_every_file_once() {
        let order = Order::new(50, true, Some(17));
        assert_eq!(order.first(), Some(17));
        let mut all = order.files.clone();
        all.sort_unstable();
        assert!(all.into_iter().eq(0..50));
        let last = order.files[49];
        assert_eq!(order.step(last, 1, false), None);
        assert_eq!(order.step(last, 1, true), Some(17));
        assert_eq!(order.step(17, -1, true), Some(last));
        assert_eq!(Order::new(3, false, None).step(0, 1, false), Some(1));
        assert_eq!(Order::new(0, true, None).first(), None);
    }
}
