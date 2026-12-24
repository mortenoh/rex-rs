//! Streams samples to one of the machine's sound output devices.

#[cfg(feature = "player")]
mod decode;
#[cfg(feature = "player")]
mod player;
#[cfg(feature = "player")]
mod resample;
mod sound;
pub mod spectrum;

#[cfg(feature = "player")]
pub use decode::{EXTENSIONS, Tags, Track};
#[cfg(feature = "player")]
#[cfg(feature = "player")]
pub use player::{Now, Player};
#[cfg(feature = "player")]
pub use resample::Resampler;
pub use sound::Sound;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream};

#[derive(Default)]
struct Shared {
    queue: VecDeque<[f32; 2]>,
    last: [f32; 2],
    played: u64,
    /// The peak level sent to the device since it was last read.
    peak: f32,
    problem: Option<String>,
    /// The number of samples missing during playback.
    missed: u64,
    gaps: u64,
    /// Playback starts, or resumes after a gap, once this many samples are queued.
    cushion: usize,
    filling: bool,
    /// Nothing is played for now, and the queue waits.
    held: bool,
    /// The factor for all samples, and what it is moving towards. A sudden change would
    /// click.
    volume: f32,
    wanted: f32,
}

/// Buffer length in seconds. Delays shorter than this are inaudible.
const CUSHION: f64 = 0.08;

pub struct Audio {
    shared: Arc<Mutex<Shared>>,
    /// Playback stops when this is dropped.
    stream: Stream,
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
    /// Opens the named device, or the system default if it is not available.
    pub fn open(wanted: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let found = wanted.and_then(|w| host.output_devices().ok()?.find(|d| name(d) == w));
        let device = found
            .or_else(|| host.default_output_device())
            .ok_or("this machine has no sound output device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        if config.sample_format() != SampleFormat::F32 {
            return Err(format!("{} wants another sample format", name(&device)));
        }
        let config = config.config();
        let channels = usize::from(config.channels);
        let rate = f64::from(config.sample_rate);
        let shared = Arc::new(Mutex::new(Shared {
            cushion: (rate * CUSHION) as usize,
            filling: true,
            volume: 1.0,
            wanted: 1.0,
            ..Shared::default()
        }));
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
            stream,
            device: name(&device),
            rate,
        })
    }

    /// The recommended number of queued samples for programs that generate sound in
    /// real time.
    pub fn cushion(&self) -> usize {
        lock(&self.shared).cushion
    }

    /// The number of samples waiting to be played.
    pub fn waiting(&self) -> usize {
        lock(&self.shared).queue.len()
    }

    /// Queues samples. Anything beyond a quarter of a second is dropped to limit delay.
    pub fn push(&self, samples: impl Iterator<Item = [f32; 2]>) {
        let most = (self.rate / 4.0) as usize;
        let mut s = lock(&self.shared);
        let room = most.saturating_sub(s.queue.len());
        s.queue.extend(samples.take(room));
    }

    /// Queues samples without a limit, for music. Use [`set_volume`](Self::set_volume),
    /// [`hold`](Self::hold) and [`clear`](Self::clear), which act at once.
    pub fn queue(&self, samples: &[[f32; 2]]) {
        lock(&self.shared).queue.extend(samples);
    }

    /// Changes the volume of everything that is played from now on, from 0 to 1.
    pub fn set_volume(&self, volume: f32) {
        lock(&self.shared).wanted = volume;
    }

    /// Pauses or resumes. The queue is kept.
    pub fn hold(&self, held: bool) {
        lock(&self.shared).held = held;
    }

    /// Lets the device rest, for a long pause, or starts it again.
    pub fn rest(&self, rests: bool) -> Result<(), String> {
        let result = if rests {
            self.stream.pause()
        } else {
            self.stream.play()
        };
        result.map_err(|e| e.to_string())
    }

    /// Drops all queued samples.
    pub fn clear(&self) {
        let mut s = lock(&self.shared);
        s.queue.clear();
        s.filling = true;
    }

    /// Plays what is queued without waiting for more.
    pub fn flush(&self) {
        lock(&self.shared).filling = false;
    }

    /// Plays a short beep, so the user can tell whether this is the right device.
    pub fn beep(&self, volume: f32) {
        self.tone(880.0, 0.2, volume);
    }

    /// A tone that fades out.
    pub fn tone(&self, hertz: f32, seconds: f32, volume: f32) {
        let count = (self.rate as f32 * seconds) as usize;
        let rate = self.rate as f32;
        let mut s = lock(&self.shared);
        s.filling = false;
        s.queue.extend((0..count).map(|i| {
            let t = i as f32 / rate;
            let fade = 1.0 - i as f32 / count as f32;
            [(t * hertz * std::f32::consts::TAU).sin() * fade * volume * 0.5; 2]
        }));
    }

    /// The peak level sent to the device since the last call.
    pub fn peak(&self) -> f32 {
        std::mem::take(&mut lock(&self.shared).peak)
    }

    pub fn played(&self) -> u64 {
        lock(&self.shared).played
    }

    /// The number of times playback ran out of samples, and how many were missing.
    pub fn gaps(&self) -> (u64, u64) {
        let s = lock(&self.shared);
        (s.gaps, s.missed)
    }

    pub fn problem(&self) -> Option<String> {
        lock(&self.shared).problem.clone()
    }
}

/// Writes to the first two channels, left and right. Mono devices get a mix of both.
fn fill(s: &mut Shared, out: &mut [f32], channels: usize) {
    s.filling &= s.queue.len() < s.cushion;
    for frame in out.chunks_mut(channels.max(1)) {
        let next = if s.filling || s.held {
            None
        } else {
            s.queue.pop_front()
        };
        s.volume += (s.wanted - s.volume) * 0.002;
        if let Some(v) = next {
            s.last = v.map(|v| v * s.volume);
            s.played += 1;
        } else {
            // Fade out when no samples are left, to avoid a click.
            s.last = s.last.map(|v| v * 0.995);
            if s.played > 0 && !s.held {
                s.missed += 1;
                s.gaps += u64::from(!s.filling);
            }
            // One longer pause sounds better than many short ones.
            s.filling |= !s.held;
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

    fn quiet() -> Shared {
        Shared {
            volume: 1.0,
            wanted: 1.0,
            ..Shared::default()
        }
    }

    #[test]
    fn a_pause_keeps_the_queue_and_volume_changes_are_smooth() {
        let mut s = quiet();
        s.queue.extend([[1.0; 2]; 5000]);
        let mut out = vec![0.0; 100];
        fill(&mut s, &mut out, 1);
        s.held = true;
        fill(&mut s, &mut out, 1);
        assert_eq!((s.queue.len(), s.gaps, s.missed), (4900, 0, 0));
        s.held = false;
        s.wanted = 0.0;
        let mut out = vec![0.0; 4900];
        fill(&mut s, &mut out, 1);
        assert_eq!((s.played, s.gaps), (5000, 0));
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01));
        assert!(out[4899] < 0.001);
    }

    #[test]
    fn fills_the_cushion_before_it_goes_on() {
        let mut s = Shared {
            cushion: 3,
            filling: true,
            ..quiet()
        };
        let mut out = [0.0; 2];
        s.queue.extend([[0.5; 2]; 2]);
        fill(&mut s, &mut out, 1);
        assert_eq!((s.played, s.gaps, s.missed), (0, 0, 0));
        s.queue.push_back([0.5; 2]);
        fill(&mut s, &mut out, 1);
        assert_eq!((s.played, out[1]), (2, 0.5));
        fill(&mut s, &mut out, 1);
        assert_eq!((s.played, s.gaps, s.missed), (3, 1, 1));
        s.queue.push_back([0.5; 2]);
        fill(&mut s, &mut out, 1);
        assert_eq!((s.played, s.gaps, s.missed), (3, 1, 3));
    }

    #[test]
    fn plays_on_two_channels_and_fades_at_the_end() {
        let mut s = quiet();
        s.queue.push_back([0.5, 0.25]);
        let mut out = [9.0; 8];
        fill(&mut s, &mut out, 4);
        assert_eq!(out[..4], [0.5, 0.25, 0.0, 0.0]);
        assert!(out[4] > 0.4 && out[4] < 0.5);
        assert_eq!((s.played, s.peak), (1, 0.5));
    }
}
