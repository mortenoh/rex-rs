use rex_audio::{self as audio, Audio};
use rex_block::serde_json::{Value, json};
use serde::{Deserialize, Serialize};

/// Games are quiet compared to music, so they are played a little louder.
const GAIN: f32 = 1.5;
/// How much the sample rate may be adjusted. Nobody can hear half a percent.
const ADJUST: f64 = 0.005;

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

/// Plays the sound of a game.
#[derive(Default)]
pub struct Speaker {
    pub settings: Sound,
    /// Always plays at volume 0, for tests.
    pub silent: bool,
    audio: Option<Audio>,
    loudest: f32,
    /// The position between two samples while resampling, and the last sample.
    place: f64,
    last: [f32; 2],
}

impl Speaker {
    pub fn new(settings: Sound, silent: bool) -> Self {
        Self {
            settings,
            silent,
            ..Self::default()
        }
    }

    /// Opens the output device. Without one the game still runs, silently.
    pub fn open(&mut self) -> Result<(), String> {
        self.audio = None;
        self.loudest = 0.0;
        let audio = Audio::open(self.settings.output.as_deref());
        self.audio = Some(audio.map_err(|e| format!("no sound: {e}"))?);
        Ok(())
    }

    /// Stops the sound immediately.
    pub fn close(&mut self) {
        self.audio = None;
    }

    pub fn is_open(&self) -> bool {
        self.audio.is_some()
    }

    pub fn is_muted(&self) -> bool {
        self.silent || self.settings.muted
    }

    pub fn change_volume(&mut self, by: i8) {
        let volume = self.settings.volume.saturating_add_signed(by);
        self.settings.volume = volume.min(100);
    }

    /// Switches to the next output device and returns its name. Plays a short tone on it,
    /// unless muted.
    pub fn next_output(&mut self) -> Result<String, String> {
        let all = audio::devices();
        let now = self.audio.as_ref().map(|a| a.device.as_str());
        let at = all.iter().position(|d| Some(d.as_str()) == now);
        let next = at.map_or(0, |i| i + 1) % all.len().max(1);
        self.settings.output = all.get(next).cloned();
        self.open()?;
        let audio = self.audio.as_ref().ok_or("no sound")?;
        if !self.is_muted() {
            audio.beep(f32::from(self.settings.volume) / 100.0);
        }
        Ok(audio.device.clone())
    }

    /// The sample rate at which the game should make its sound. The clocks of the game
    /// and the sound card drift apart, so this is slightly higher when little sound is
    /// waiting, and lower when much is. `None` without an output device.
    pub fn rate(&self) -> Option<f64> {
        let audio = self.audio.as_ref()?;
        let target = audio.cushion() as f64;
        let off = (target - audio.waiting() as f64) / target;
        Some(audio.rate * (1.0 + off.clamp(-1.0, 1.0) * ADJUST))
    }

    /// Plays stereo samples from -1 to 1, made at [`rate`](Self::rate).
    pub fn push(&mut self, samples: &[[f32; 2]]) {
        let louder = |m: f32, s: &[f32; 2]| m.max(s[0].abs()).max(s[1].abs());
        self.loudest = samples.iter().fold(self.loudest * 0.98, louder);
        let volume = if self.is_muted() {
            0.0
        } else {
            f32::from(self.settings.volume) / 100.0
        };
        if let Some(audio) = &self.audio {
            let set = |s: f32| (s * volume * GAIN).clamp(-1.0, 1.0);
            audio.push(samples.iter().map(|s| s.map(set)));
        }
    }

    /// Like [`push`](Self::push), for games that always make their sound at a fixed rate.
    pub fn push_at(&mut self, rate: f64, samples: &[[f32; 2]]) {
        let to = self.rate().unwrap_or(rate);
        let samples = self.resample(rate / to, samples);
        self.push(&samples);
    }

    /// Reads the samples in steps of `step`, on straight lines between them.
    fn resample(&mut self, step: f64, samples: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let mut out = Vec::with_capacity((samples.len() as f64 / step) as usize + 1);
        for next in samples {
            while self.place < 1.0 {
                let at = self.place as f32;
                let mix = |i: usize| self.last[i] + (next[i] - self.last[i]) * at;
                out.push([mix(0), mix(1)]);
                self.place += step;
            }
            self.place -= 1.0;
            self.last = *next;
        }
        out
    }

    /// The state of the output, for a `status` method.
    pub fn status(&self) -> Value {
        let a = self.audio.as_ref();
        json!({
            "device": a.map(|a| &a.device),
            "devices": audio::devices(),
            "played": a.map_or(0, Audio::played),
            "loudest": self.loudest,
            "gaps": a.map(Audio::gaps),
            "waiting": a.map(Audio::waiting),
            "to_device": a.map_or(0.0, Audio::peak),
            "volume": self.settings.volume,
            "muted": self.is_muted(),
            "problem": a.and_then(Audio::problem),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_the_length_and_the_shape() {
        let mut speaker = Speaker::default();
        // A straight line stays one, also across the borders between frames.
        let line: Vec<_> = (0..2000).map(|i| [i as f32; 2]).collect();
        let mut out = Vec::new();
        for frame in line.chunks(367) {
            out.extend(speaker.resample(0.5, frame));
        }
        assert_eq!(out.len(), 4000);
        assert!(
            out[2..]
                .windows(2)
                .all(|w| (w[1][0] - w[0][0] - 0.5).abs() < 0.01)
        );
        // Fewer samples than there were.
        let fewer = Speaker::default().resample(2.0, &line);
        assert_eq!(fewer.len(), 1000);
    }

    #[test]
    fn the_volume_stays_in_range() {
        let mut speaker = Speaker::default();
        for _ in 0..9 {
            speaker.change_volume(10);
        }
        assert_eq!(speaker.settings.volume, 100);
        for _ in 0..12 {
            speaker.change_volume(-10);
        }
        assert_eq!(speaker.settings.volume, 0);
    }
}
