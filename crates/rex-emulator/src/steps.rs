//! Turns the steps of a sound chip into samples without false notes.
//!
//! Old sound chips jump from one level to the next, at moments that rarely match a sample.
//! Taking the level at the time of each sample adds notes that are not in the sound.
//! [`Steps`] replaces every jump by a smooth one that contains only frequencies which the
//! samples can hold.

use std::f32::consts::PI;
use std::sync::LazyLock;

/// The number of samples that a jump is spread over.
const WIDTH: usize = 16;
/// The positions between two samples that are told apart.
const PARTS: usize = 64;
/// The frequencies to keep, as a part of what the samples can hold.
const KEEP: f32 = 0.9;
/// Removes the constant part of the sound, as the capacitors of a console do.
const LEAK: f32 = 0.998;

/// For each position, how much of the jump happens at each sample.
static KERNEL: LazyLock<[[f32; WIDTH]; PARTS]> = LazyLock::new(|| {
    let mut all = [[0.0; WIDTH]; PARTS];
    for (part, row) in all.iter_mut().enumerate() {
        for (i, v) in row.iter_mut().enumerate() {
            let middle = (WIDTH / 2) as f32 - 1.0 + part as f32 / PARTS as f32;
            let x = i as f32 - middle;
            let wave = if x == 0.0 {
                1.0
            } else {
                (PI * KEEP * x).sin() / (PI * KEEP * x)
            };
            // A Blackman window
            let at = PI * x / (WIDTH / 2) as f32;
            let window = 0.42 + 0.5 * at.cos() + 0.08 * (2.0 * at).cos();
            *v = wave
                * if x.abs() < (WIDTH / 2) as f32 {
                    window
                } else {
                    0.0
                };
        }
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|v| *v /= sum);
    }
    all
});

#[derive(Clone, Debug, Default)]
pub struct Steps {
    changes: [f32; WIDTH],
    first: usize,
    level: f32,
}
rex_state::state!(Steps {
    changes,
    first,
    level
});

impl Steps {
    /// Adds a jump at a point of time between the last sample and the next one, from 0
    /// to 1.
    pub fn add(&mut self, at: f32, by: f32) {
        let part = ((at * PARTS as f32) as usize).min(PARTS - 1);
        for (i, v) in KERNEL[part].iter().enumerate() {
            self.changes[(self.first + i) % WIDTH] += v * by;
        }
    }

    /// The next sample. It is eight samples late.
    pub fn sample(&mut self) -> f32 {
        self.level = self.level * LEAK + std::mem::take(&mut self.changes[self.first]);
        self.first = (self.first + 1) % WIDTH;
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The strength of a frequency, given as a part of the sample rate.
    fn strength(samples: &[f32], frequency: f32) -> f32 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in samples.iter().enumerate() {
            let window = 0.5 - 0.5 * (2.0 * PI * i as f32 / samples.len() as f32).cos();
            let at = (2.0 * PI * frequency * i as f32) % (2.0 * PI);
            re += s * window * at.cos();
            im += s * window * at.sin();
        }
        (re * re + im * im).sqrt() * 4.0 / samples.len() as f32
    }

    #[test]
    fn a_high_note_has_no_false_ones() {
        // A square wave of 0.11 times the rate. Its ninth harmonic, 0.99, would be heard
        // as a deep note of 0.01.
        let (mut steps, mut plain, mut out) = (Steps::default(), Vec::new(), Vec::new());
        let (mut phase, mut level) = (0.0f64, -1.0f32);
        for _ in 0..8000 {
            const FINE: usize = 100;
            for i in 0..FINE {
                phase = (phase + 0.11 / FINE as f64).fract();
                let new = if phase < 0.5 { 1.0 } else { -1.0 };
                if new != level {
                    steps.add(i as f32 / FINE as f32, new - level);
                    level = new;
                }
            }
            plain.push(level);
            out.push(steps.sample());
        }
        let (plain, out) = (&plain[4000..], &out[4000..]);
        assert!(strength(plain, 0.01) > 0.05, "{}", strength(plain, 0.01));
        assert!(strength(out, 0.01) < 0.002, "{}", strength(out, 0.01));
        // The note itself stays as it is: 4 / pi.
        assert!((strength(out, 0.11) - 1.27).abs() < 0.05);
    }
}
