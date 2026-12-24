//! Measures how loud each pitch is, for a spectrum display.

use std::f32::consts::PI;

/// The number of samples that [`bands`] looks at. At 48,000 samples per second this is
/// the last twelfth of a second.
pub const SAMPLES: usize = 4096;
/// The lowest and highest tones shown, in hertz.
const LOW: f32 = 40.0;
const HIGH: f32 = 16_000.0;
/// The quietest level that is shown, in decibels.
const QUIET: f32 = -60.0;

/// A Fourier transform in place, for a number of values that is a power of two.
fn transform(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let shift = usize::BITS - n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> shift;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        for k in 0..half {
            let (sin, cos) = (-PI * k as f32 / half as f32).sin_cos();
            for a in (k..n).step_by(half * 2) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        half *= 2;
    }
}

/// The loudness of `count` bands from low to high tones, each from 0 to 1. Every band
/// covers the same musical distance. Expects at least [`SAMPLES`] samples and uses the
/// last ones; with fewer, everything is silent.
pub fn bands(samples: &[[f32; 2]], rate: f64, count: usize) -> Vec<f32> {
    let Some(from) = samples.len().checked_sub(SAMPLES) else {
        return vec![0.0; count];
    };
    // Fading in and out keeps loud tones from spilling into all other bands.
    let fade = |i: usize| 0.5 - 0.5 * (2.0 * PI * i as f32 / SAMPLES as f32).cos();
    let mut re: Vec<_> = samples[from..]
        .iter()
        .enumerate()
        .map(|(i, s)| (s[0] + s[1]) / 2.0 * fade(i))
        .collect();
    let mut im = vec![0.0; SAMPLES];
    transform(&mut re, &mut im);
    // A tone at full volume has the level 1.
    let level = |i: usize| re[i].hypot(im[i]) * 4.0 / SAMPLES as f32;
    let place = |hertz: f32| hertz * SAMPLES as f32 / rate as f32;
    let edge = |i: usize| place(LOW * (HIGH / LOW).powf(i as f32 / count.max(1) as f32));
    let last = SAMPLES / 2 - 1;
    (0..count)
        .map(|i| {
            let (from, to) = (edge(i), edge(i + 1));
            let (first, end) = (from.ceil() as usize, (to.ceil() as usize).min(last));
            let loudest = if first < end {
                (first..end).map(level).fold(0.0, f32::max)
            } else {
                // Low bands are narrower than the distance between two measured tones.
                let middle = f32::midpoint(from, to).min(last as f32 - 1.0);
                let part = middle.fract();
                level(middle as usize) * (1.0 - part) + level(middle as usize + 1) * part
            };
            // Music gets quieter towards high tones. This evens it out.
            let tilt = 3.0 * (i as f32 / count as f32 * (HIGH / LOW).log2() - 4.0);
            let decibels = 20.0 * loudest.max(1e-9).log10() + tilt;
            (1.0 - decibels / QUIET).clamp(0.0, 1.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_shows_in_its_band() {
        for (hertz, rate) in [
            (100.0f32, 48_000.0f32),
            (1000.0, 44_100.0),
            (9000.0, 96_000.0),
        ] {
            let one = |i: usize| (i as f32 / rate * hertz * 2.0 * PI).sin() * 0.5;
            let samples: Vec<_> = (0..SAMPLES * 2).map(|i| [one(i); 2]).collect();
            let bands = bands(&samples, rate.into(), 48);
            let (at, loudest) = bands
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            let expected = (hertz / LOW).ln() / (HIGH / LOW).ln() * 48.0;
            assert!(
                (at as f32 + 0.5 - expected).abs() <= 1.0,
                "{hertz}: {at} {expected}"
            );
            assert!(*loudest > 0.7, "{loudest}");
            let elsewhere = bands.iter().enumerate().filter(|(i, _)| i.abs_diff(at) > 8);
            assert!(
                elsewhere.fold(0.0, |m: f32, b| m.max(*b.1)) < 0.35,
                "{bands:?}"
            );
        }
        assert_eq!(bands(&[[0.0; 2]; SAMPLES], 48_000.0, 3), [0.0; 3]);
        assert_eq!(bands(&[], 48_000.0, 3), [0.0; 3]);
    }
}
