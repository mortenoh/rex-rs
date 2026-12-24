use serde::{Deserialize, Serialize};

/// The sound settings that a block should save.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    /// In percent.
    pub volume: u8,
    pub muted: bool,
    /// The output device, or `None` for the default one.
    pub output: Option<String>,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 50,
            muted: false,
            output: None,
        }
    }
}

impl Sound {
    /// Changes the volume by this many percent.
    pub fn change_volume(&mut self, by: i8) {
        self.volume = self.volume.saturating_add_signed(by).min(100);
    }

    /// The factor for samples: 0 when muted, and 1 at full volume.
    pub fn factor(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            f32::from(self.volume) / 100.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_stays_in_range() {
        let mut sound = Sound::default();
        for _ in 0..9 {
            sound.change_volume(10);
        }
        assert_eq!(sound.volume, 100);
        for _ in 0..12 {
            sound.change_volume(-10);
        }
        assert_eq!(sound.volume, 0);
    }
}
