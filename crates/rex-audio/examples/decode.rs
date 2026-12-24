//! Decodes music files without playing them, and tells what is in them.

use std::path::Path;
use std::time::Instant;

use rex_audio::Track;

fn main() {
    for name in std::env::args().skip(1) {
        let start = Instant::now();
        let decode = || -> Result<String, String> {
            let mut track = Track::open(Path::new(&name))?;
            let mut samples = Vec::new();
            while track.read(&mut samples)? {}
            let seconds = samples.len() as f64 / track.rate;
            let loudest = samples
                .iter()
                .flatten()
                .fold(0.0, |m: f32, s| m.max(s.abs()));
            let middle = track.length.unwrap_or(seconds) / 2.0;
            track.seek(middle)?;
            let mut rest = Vec::new();
            while track.read(&mut rest)? {}
            let end = &samples[samples.len().saturating_sub(rest.len())..];
            let same = end
                .iter()
                .zip(&rest)
                .filter(|(a, b)| (a[0] - b[0]).abs() < 0.01);
            Ok(format!(
                "{seconds:.2} s of {:?}, {} Hz, loudest {loudest:.2}, after a seek {:.2} s, {:.0}% the same, {:?}",
                track.length,
                track.rate,
                rest.len() as f64 / track.rate,
                same.count() as f64 / rest.len().max(1) as f64 * 100.0,
                track.tags
            ))
        };
        println!(
            "{name}: {} ({:.0?})",
            decode().unwrap_or_else(|e| e),
            start.elapsed()
        );
    }
}
