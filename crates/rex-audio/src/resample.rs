/// Samples on each side of the wanted one that count.
const SIDE: usize = 24;
/// The number of positions between two samples for which weights are stored.
const PHASES: usize = 512;

/// Changes the sample rate of music. It uses a windowed sinc filter, so that high tones
/// neither get lost nor come back as false lower ones.
pub struct Resampler {
    /// How many input samples one output sample takes.
    step: f64,
    /// The weights for every phase, and the first ones again for the end of the range.
    weights: Vec<f32>,
    side: usize,
    /// The last input samples.
    kept: Vec<[f32; 2]>,
    /// The position of the next output sample in `kept`.
    at: f64,
}

impl Resampler {
    pub fn new(from: f64, to: f64) -> Self {
        let step = from / to;
        // When there are fewer samples than before, tones that they cannot hold must go.
        let cut = (1.0 / step).min(1.0) * 0.97;
        let side = (SIDE as f64 * step.max(1.0)).ceil() as usize;
        let mut weights = Vec::with_capacity((PHASES + 1) * side * 2);
        for phase in 0..=PHASES {
            let part = phase as f64 / PHASES as f64;
            let one = |i: usize| {
                let x = i as f64 - (side as f64 - 1.0) - part;
                let y = std::f64::consts::PI * x * cut;
                let sinc = if y.abs() < 1e-9 { 1.0 } else { y.sin() / y };
                // The Blackman window.
                let w = (x / side as f64).clamp(-1.0, 1.0) * std::f64::consts::PI;
                sinc * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            };
            let all: Vec<f64> = (0..side * 2).map(one).collect();
            let sum: f64 = all.iter().sum();
            weights.extend(all.iter().map(|w| (w / sum) as f32));
        }
        Self {
            step,
            weights,
            side,
            // Silence before the first sample, which then keeps its place in time.
            kept: vec![[0.0; 2]; side - 1],
            at: side as f64 - 1.0,
        }
    }

    /// Appends the samples in the new rate. The last few come with the next call.
    pub fn push(&mut self, samples: &[[f32; 2]], out: &mut Vec<[f32; 2]>) {
        if self.step == 1.0 {
            out.extend(samples);
            return;
        }
        self.kept.extend(samples);
        let width = self.side * 2;
        while self.at as usize + self.side < self.kept.len() {
            let whole = self.at as usize;
            let phase = (self.at - whole as f64) * PHASES as f64;
            let (index, part) = (phase as usize, phase.fract() as f32);
            let near = &self.weights[index * width..][..width];
            let far = &self.weights[(index + 1) * width..][..width];
            let from = &self.kept[whole + 1 - self.side..][..width];
            let mut sum = [0.0; 2];
            for ((s, a), b) in from.iter().zip(near).zip(far) {
                let w = a + (b - a) * part;
                sum = [sum[0] + s[0] * w, sum[1] + s[1] * w];
            }
            out.push(sum);
            self.at += self.step;
        }
        let gone = (self.at as usize + 1 - self.side).min(self.kept.len());
        self.kept.drain(..gone);
        self.at -= gone as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f64, rate: f64) -> Vec<[f32; 2]> {
        let one = |i: usize| (i as f64 / rate * hertz * std::f64::consts::TAU).sin() as f32;
        (0..rate as usize).map(|i| [one(i), -one(i)]).collect()
    }

    fn change(from: f64, to: f64, hertz: f64) -> Vec<[f32; 2]> {
        let (mut resampler, mut out) = (Resampler::new(from, to), Vec::new());
        for part in tone(hertz, from).chunks(777) {
            resampler.push(part, &mut out);
        }
        out
    }

    #[test]
    fn a_tone_stays_the_same_tone() {
        for (from, to, hertz) in [
            (44100.0, 48000.0, 1000.0),
            (44100.0, 48000.0, 15000.0),
            (96000.0, 48000.0, 9000.0),
            (22050.0, 48000.0, 440.0),
        ] {
            let out = change(from, to, hertz);
            assert!((out.len() as f64 - to).abs() < 100.0, "{}", out.len());
            let right = tone(hertz, to);
            let middle = 2000..out.len() - 2000;
            let worst = middle.map(|i| (out[i][0] - right[i][0]).abs().max(out[i][0] + out[i][1]));
            let worst = worst.fold(0.0, f32::max);
            assert!(worst < 0.002, "{from} {to} {hertz}: {worst}");
        }
    }

    #[test]
    fn tones_that_do_not_fit_disappear() {
        let out = change(96000.0, 44100.0, 30000.0);
        let loudest = out[1000..].iter().fold(0.0, |m: f32, s| m.max(s[0].abs()));
        assert!(loudest < 0.002, "{loudest}");
    }
}
