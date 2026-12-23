//! A stream of samples to one of the machine's sound devices.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream};

#[derive(Default)]
struct Shared {
    queue: VecDeque<[f32; 2]>,
    last: [f32; 2],
    played: u64,
    /// The loudest value given to the device since the last look.
    peak: f32,
    problem: Option<String>,
}

pub struct Audio {
    shared: Arc<Mutex<Shared>>,
    /// The sound ends when this is dropped.
    _stream: Stream,
    pub device: String,
    pub rate: f64,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn name(device: &Device) -> String {
    device
        .description()
        .map_or_else(|_| "unknown".into(), |d| d.name().to_owned())
}

pub fn devices() -> Vec<String> {
    let all = cpal::default_host().output_devices();
    all.map_or_else(|_| Vec::new(), |all| all.map(|d| name(&d)).collect())
}

impl Audio {
    /// Uses the system's own choice when the device is not there.
    pub fn open(wanted: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let found = wanted.and_then(|w| host.output_devices().ok()?.find(|d| name(d) == w));
        let device = found
            .or_else(|| host.default_output_device())
            .ok_or("this machine has no sound device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        if config.sample_format() != SampleFormat::F32 {
            return Err(format!("{} wants another sample format", name(&device)));
        }
        let config = config.config();
        let channels = usize::from(config.channels);
        let rate = f64::from(config.sample_rate);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (play, fail) = (shared.clone(), shared.clone());
        let stream = device
            .build_output_stream::<f32, _, _>(
                config,
                move |out, _| fill(&mut lock(&play), out, channels),
                move |e| lock(&fail).problem = Some(e.to_string()),
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            _stream: stream,
            device: name(&device),
            rate,
        })
    }

    /// How many samples wait to be played.
    pub fn waiting(&self) -> usize {
        lock(&self.shared).queue.len()
    }

    /// Samples beyond a quarter of a second are left out, to not fall behind.
    pub fn push(&self, samples: impl Iterator<Item = [f32; 2]>) {
        let most = (self.rate / 4.0) as usize;
        let mut s = lock(&self.shared);
        let room = most.saturating_sub(s.queue.len());
        s.queue.extend(samples.take(room));
    }

    /// Lets a person hear that this is the right device.
    pub fn beep(&self, volume: f32) {
        self.tone(880.0, 0.2, volume);
    }

    /// A tone that fades away.
    pub fn tone(&self, hertz: f32, seconds: f32, volume: f32) {
        let count = (self.rate as f32 * seconds) as usize;
        let rate = self.rate as f32;
        lock(&self.shared).queue.extend((0..count).map(|i| {
            let t = i as f32 / rate;
            let fade = 1.0 - i as f32 / count as f32;
            [(t * hertz * std::f32::consts::TAU).sin() * fade * volume * 0.5; 2]
        }));
    }

    /// The loudest value that the device took since the last call.
    pub fn peak(&self) -> f32 {
        std::mem::take(&mut lock(&self.shared).peak)
    }

    pub fn played(&self) -> u64 {
        lock(&self.shared).played
    }

    pub fn problem(&self) -> Option<String> {
        lock(&self.shared).problem.clone()
    }
}

/// The first two channels are left and right. A device with one gets both.
fn fill(s: &mut Shared, out: &mut [f32], channels: usize) {
    for frame in out.chunks_mut(channels.max(1)) {
        if let Some(v) = s.queue.pop_front() {
            s.last = v;
            s.played += 1;
        } else {
            // Fades out where there is nothing, and does not click.
            s.last = s.last.map(|v| v * 0.995);
        }
        let [left, right] = s.last;
        s.peak = s.peak.max(left.abs()).max(right.abs());
        for (i, v) in frame.iter_mut().enumerate() {
            *v = match i {
                0 if channels == 1 => (left + right) / 2.0,
                0 => left,
                1 => right,
                _ => 0.0,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_on_two_channels_and_fades_at_the_end() {
        let mut s = Shared::default();
        s.queue.push_back([0.5, 0.25]);
        let mut out = [9.0; 8];
        fill(&mut s, &mut out, 4);
        assert_eq!(out[..4], [0.5, 0.25, 0.0, 0.0]);
        assert!(out[4] > 0.4 && out[4] < 0.5);
        assert_eq!((s.played, s.peak), (1, 0.5));
    }
}
