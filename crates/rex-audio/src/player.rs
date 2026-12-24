//! Plays music files in a thread of its own, so that a busy block does not interrupt
//! them.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::spectrum::SAMPLES;
use crate::{Audio, Resampler, Sound, Tags, Track};

/// How many seconds to decode ahead.
const AHEAD: f64 = 1.0;
/// How often to decode more.
const OFTEN: Duration = Duration::from_millis(40);
/// The device rests after a pause of this length.
const LONG: Duration = Duration::from_secs(3);
/// Stops after this many unplayable files in a row.
const FAILED: u32 = 20;
/// The sample rate of a player that makes no sound.
const RATE: f64 = 48_000.0;

/// What is being played.
#[derive(Clone, Debug, Default)]
pub struct Now {
    pub path: Option<PathBuf>,
    pub tags: Tags,
    /// Seconds from the start of the file, as heard.
    pub at: f64,
    /// The length in seconds, if known.
    pub length: Option<f64>,
    pub playing: bool,
    /// Counts the files that were started. It changes when the next one starts by itself.
    pub number: u64,
    /// The last file has been played to its end.
    pub ended: bool,
    pub error: Option<String>,
    /// The last file that could not be played and was skipped, and why.
    pub skipped: Option<(PathBuf, String)>,
    /// The output device, once open.
    pub device: Option<String>,
    /// How often the sound was interrupted.
    pub gaps: u64,
}

enum Order {
    Open(PathBuf, f64, bool),
    Next(VecDeque<PathBuf>),
    Play(bool),
    Seek(f64),
    Sound(Sound),
    Output(Option<String>),
}

#[derive(Default)]
struct Shared {
    now: Now,
    /// When `now` was written.
    since: Option<Instant>,
    /// The latest samples in the order in which they are played, at the rate of the
    /// device, and how many of them were not heard yet.
    recent: VecDeque<[f32; 2]>,
    waiting: usize,
    rate: f64,
}

/// Plays one file after another. Nothing is played before [`open`](Self::open).
/// Dropping it stops the sound.
pub struct Player {
    orders: Sender<Order>,
    shared: Arc<Mutex<Shared>>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Player {
    /// With `silent`, no device is opened and the music only seems to play, for tests.
    pub fn new(sound: Sound, silent: bool) -> Self {
        let (orders, inbox) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let worker = Worker {
            shared: shared.clone(),
            sound,
            silent,
            out: None,
            track: None,
            next: VecDeque::new(),
            resampler: None,
            sections: VecDeque::new(),
            queued: 0,
            playing: false,
            paused: Instant::now(),
            number: 0,
            ended: false,
            error: None,
            skipped: None,
            failed: 0,
        };
        thread::spawn(move || worker.run(&inbox));
        Self { orders, shared }
    }

    fn order(&self, order: Order) {
        // The thread only ends together with the player.
        let _ = self.orders.send(order);
    }

    /// Opens a file and starts `at` this many seconds, playing or paused.
    pub fn open(&self, path: impl Into<PathBuf>, at: f64, playing: bool) {
        self.order(Order::Open(path.into(), at, playing));
    }

    /// Sets the files to continue with, without a gap. Give more than one, because those
    /// that cannot be played are skipped.
    pub fn set_next(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.order(Order::Next(paths.into_iter().collect()));
    }

    pub fn play(&self, playing: bool) {
        self.order(Order::Play(playing));
    }

    pub fn seek(&self, seconds: f64) {
        self.order(Order::Seek(seconds));
    }

    /// Changes the volume.
    pub fn set_sound(&self, sound: Sound) {
        self.order(Order::Sound(sound));
    }

    /// Continues on another output device, or on the default one.
    pub fn set_output(&self, name: Option<String>) {
        self.order(Order::Output(name));
    }

    pub fn now(&self) -> Now {
        let shared = lock(&self.shared);
        let mut now = shared.now.clone();
        now.at += shared.passed();
        if let Some(length) = now.length {
            now.at = now.at.min(length);
        }
        now
    }

    /// The latest samples that were heard, and how many there are per second, for a
    /// spectrum. The volume makes no difference.
    pub fn heard(&self) -> (Vec<[f32; 2]>, f64) {
        let shared = lock(&self.shared);
        let passed = (shared.passed() * shared.rate) as usize;
        let end = shared.recent.len() - shared.waiting.saturating_sub(passed);
        let range = end.saturating_sub(SAMPLES)..end;
        (shared.recent.range(range).copied().collect(), shared.rate)
    }
}

impl Shared {
    /// The seconds since the last report, during which the music went on.
    fn passed(&self) -> f64 {
        let since = self.since.filter(|_| self.now.playing);
        since.map_or(0.0, |s| {
            let most = self.waiting as f64 / self.rate.max(1.0);
            s.elapsed().as_secs_f64().min(most)
        })
    }
}

/// Where the samples go.
enum Out {
    Device(Box<Audio>),
    /// Takes samples as fast as a device would, and drops them.
    Nowhere {
        waiting: f64,
        since: Instant,
        held: bool,
    },
}

impl Out {
    fn rate(&self) -> f64 {
        match self {
            Self::Device(audio) => audio.rate,
            Self::Nowhere { .. } => RATE,
        }
    }

    fn waiting(&mut self) -> usize {
        match self {
            Self::Device(audio) => audio.waiting(),
            Self::Nowhere {
                waiting,
                since,
                held,
            } => {
                let passed = std::mem::replace(since, Instant::now()).elapsed();
                if !*held {
                    *waiting = (*waiting - passed.as_secs_f64() * RATE).max(0.0);
                }
                *waiting as usize
            }
        }
    }

    fn queue(&mut self, samples: &[[f32; 2]]) {
        self.waiting();
        match self {
            Self::Device(audio) => audio.queue(samples),
            Self::Nowhere { waiting, .. } => *waiting += samples.len() as f64,
        }
    }

    fn hold(&mut self, hold: bool) {
        self.waiting();
        match self {
            Self::Device(audio) => audio.hold(hold),
            Self::Nowhere { held, .. } => *held = hold,
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Device(audio) => audio.clear(),
            Self::Nowhere { waiting, .. } => *waiting = 0.0,
        }
    }
}

/// A part of the sound that comes from one file without a jump.
struct Section {
    path: PathBuf,
    tags: Tags,
    length: Option<f64>,
    number: u64,
    /// The number of samples queued before it, and the time in the file where it starts.
    start: u64,
    offset: f64,
}

struct Worker {
    shared: Arc<Mutex<Shared>>,
    sound: Sound,
    silent: bool,
    out: Option<Out>,
    /// The file being decoded. `None` when it has been read to its end.
    track: Option<Track>,
    next: VecDeque<PathBuf>,
    /// Converts from the first rate to that of the device.
    resampler: Option<(f64, Resampler)>,
    /// What is in the queue. The first one is heard now.
    sections: VecDeque<Section>,
    /// The number of samples queued so far.
    queued: u64,
    playing: bool,
    /// Since when it is paused.
    paused: Instant,
    number: u64,
    ended: bool,
    error: Option<String>,
    skipped: Option<(PathBuf, String)>,
    /// The number of files in a row that could not be played.
    failed: u32,
}

impl Worker {
    fn run(mut self, orders: &Receiver<Order>) {
        loop {
            let resting = !self.playing && self.paused.elapsed() > LONG;
            let order = if resting || self.sections.is_empty() {
                if let Some(Out::Device(audio)) = &self.out {
                    let _ = audio.rest(true);
                }
                orders.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                orders.recv_timeout(OFTEN)
            };
            match order {
                Ok(order) => {
                    self.obey(order);
                    while let Ok(order) = orders.try_recv() {
                        self.obey(order);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.recover();
            self.fill();
            self.report();
        }
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Open(path, at, playing) => {
                self.playing = playing;
                self.paused = Instant::now();
                self.next.clear();
                (self.skipped, self.failed) = (None, 0);
                self.forget();
                self.start(&path, at);
                self.hold();
            }
            Order::Next(paths) => self.next = paths,
            Order::Play(playing) => {
                if self.ended && playing {
                    self.jump(0.0);
                }
                if self.playing != playing {
                    self.playing = playing;
                    self.paused = Instant::now();
                }
                self.hold();
            }
            Order::Seek(at) => self.jump(at),
            Order::Sound(sound) => {
                self.sound = Sound {
                    output: self.sound.output.take(),
                    ..sound
                };
                self.volume();
            }
            Order::Output(name) => {
                self.sound.output = name;
                self.reopen();
            }
        }
    }

    fn volume(&self) {
        if let Some(Out::Device(audio)) = &self.out {
            audio.set_volume(self.sound.factor());
        }
    }

    fn hold(&mut self) {
        // The device is only opened when there is something to hear.
        if self.playing && self.out.is_none() && !self.sections.is_empty() {
            return self.open_output();
        }
        if let Some(out) = &mut self.out {
            if let Out::Device(audio) = out
                && self.playing
                && let Err(e) = audio.rest(false)
            {
                self.error = Some(e);
            }
            out.hold(!self.playing);
        }
    }

    /// Drops everything that was not heard yet.
    fn forget(&mut self) {
        (self.track, self.ended) = (None, false);
        self.sections.clear();
        self.resampler = None;
        if let Some(out) = &mut self.out {
            out.clear();
        }
        let mut shared = lock(&self.shared);
        shared.recent.clear();
        shared.waiting = 0;
    }

    /// Plays a file after what is queued already.
    fn start(&mut self, path: &Path, at: f64) {
        self.number += 1;
        self.error = None;
        let mut section = Section {
            path: path.to_owned(),
            tags: Tags::default(),
            length: None,
            number: self.number,
            start: self.queued,
            offset: at,
        };
        let opened = Track::open(path).and_then(|mut track| {
            if at > 0.0 {
                track.seek(at)?;
            }
            Ok(track)
        });
        match opened {
            Ok(track) => {
                section.tags = track.tags.clone();
                section.length = track.length;
                self.track = Some(track);
                self.failed = 0;
            }
            Err(e) => {
                self.skipped = Some((path.to_owned(), e.clone()));
                self.error = Some(e);
                self.failed += 1;
            }
        }
        self.sections.push_back(section);
        if self.playing {
            self.open_output();
        }
    }

    /// Continues the file that is heard now from another place.
    fn jump(&mut self, at: f64) {
        let Some(section) = self.sections.pop_front() else {
            return;
        };
        let at = at.clamp(0.0, section.length.unwrap_or(f64::MAX));
        // The next file may have been started already.
        if let Some(other) = self.sections.pop_back() {
            self.next.push_front(other.path);
        }
        let number = section.number;
        self.forget();
        // It is still the same file.
        self.number = number - 1;
        self.start(&section.path, at);
    }

    fn open_output(&mut self) {
        if self.out.is_some() {
            return;
        }
        if self.silent {
            self.out = Some(Out::Nowhere {
                waiting: 0.0,
                since: Instant::now(),
                held: !self.playing,
            });
            return;
        }
        match Audio::open(self.sound.output.as_deref()) {
            Ok(audio) => {
                self.out = Some(Out::Device(Box::new(audio)));
                self.volume();
                self.hold();
            }
            Err(e) => {
                self.error = Some(format!("no sound: {e}"));
                self.playing = false;
            }
        }
    }

    /// Opens the output again and goes on from the same place.
    fn reopen(&mut self) {
        let at = self.heard().map(|(_, at)| at);
        self.out = None;
        if let Some(at) = at {
            self.jump(at);
        }
    }

    /// Continues on the default device when the current one is gone, such as headphones.
    fn recover(&mut self) {
        if let Some(Out::Device(audio)) = &self.out
            && audio.problem().is_some()
        {
            self.reopen();
        }
    }

    fn fill(&mut self) {
        if self.ended {
            return;
        }
        let Some(out) = &mut self.out else { return };
        let target = (out.rate() * AHEAD) as usize;
        let mut decoded = Vec::new();
        while out.waiting() < target {
            let Some(track) = &mut self.track else {
                let next = self.next.pop_front().filter(|_| self.failed < FAILED);
                let Some(next) = next else {
                    if let Out::Device(audio) = out {
                        audio.flush();
                    }
                    return;
                };
                return self.start(&next, 0.0);
            };
            decoded.clear();
            match track.read(&mut decoded) {
                Ok(true) => {}
                Ok(false) => {
                    self.track = None;
                    continue;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.track = None;
                    continue;
                }
            }
            // The same one serves the next file, so that there is no gap in between.
            let resampler = match &mut self.resampler {
                Some((rate, resampler)) if *rate == track.rate => resampler,
                other => {
                    let new = Resampler::new(track.rate, out.rate());
                    &mut other.insert((track.rate, new)).1
                }
            };
            let mut samples = Vec::with_capacity(decoded.len() * 2);
            resampler.push(&decoded, &mut samples);
            out.queue(&samples);
            self.queued += samples.len() as u64;
            let mut shared = lock(&self.shared);
            shared.recent.extend(&samples);
            let extra = shared.recent.len().saturating_sub(target * 2 + SAMPLES);
            shared.recent.drain(..extra);
        }
    }

    /// The number of samples in the queue, and the time in the file that is heard now.
    /// Drops the sections that are over.
    fn heard(&mut self) -> Option<(usize, f64)> {
        let (waiting, rate) = match &mut self.out {
            Some(out) => (out.waiting(), out.rate()),
            None => (0, RATE),
        };
        let place = self.queued - (waiting as u64).min(self.queued);
        while self.sections.get(1).is_some_and(|s| s.start <= place) {
            self.sections.pop_front();
        }
        let section = self.sections.front()?;
        let played = place.saturating_sub(section.start) as f64 / rate;
        Some((waiting, section.offset + played))
    }

    fn report(&mut self) {
        let Some((waiting, at)) = self.heard() else {
            return;
        };
        if self.track.is_none() && self.next.is_empty() && waiting == 0 && self.playing {
            self.ended = true;
            self.playing = false;
            self.paused = Instant::now();
        }
        let Some(section) = self.sections.front() else {
            return;
        };
        let (mut device, mut gaps) = (None, 0);
        if let Some(Out::Device(audio)) = &self.out {
            (device, gaps) = (Some(audio.device.clone()), audio.gaps().0);
        }
        let mut shared = lock(&self.shared);
        shared.now = Now {
            path: Some(section.path.clone()),
            tags: section.tags.clone(),
            at,
            length: section.length,
            playing: self.playing,
            number: section.number,
            ended: self.ended,
            error: self.error.clone(),
            skipped: self.skipped.clone(),
            device,
            gaps,
        };
        shared.since = Some(Instant::now());
        shared.waiting = waiting.min(shared.recent.len());
        shared.rate = self.out.as_ref().map_or(RATE, Out::rate);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;

    /// Writes a stereo WAV file with a tone.
    fn wav(path: &Path, hertz: f64, rate: u32, seconds: f64) {
        let count = (f64::from(rate) * seconds) as u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + count * 4).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * 4).to_le_bytes());
        bytes.extend(b"\x04\0\x10\0data");
        bytes.extend((count * 4).to_le_bytes());
        for i in 0..count {
            let v = (f64::from(i) / f64::from(rate) * hertz * std::f64::consts::TAU).sin();
            let v = ((v * 16000.0) as i16).to_le_bytes();
            bytes.extend([v, v].concat());
        }
        fs::write(path, bytes).unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rex-audio-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait(player: &Player, is: impl Fn(&Now) -> bool) -> Now {
        let start = Instant::now();
        loop {
            let now = player.now();
            if is(&now) {
                return now;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "{now:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn plays_seeks_pauses_and_goes_on_with_the_next() {
        let dir = folder("player");
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        wav(&a, 1000.0, 44_100, 30.0);
        wav(&b, 3000.0, 22_050, 0.5);
        let player = Player::new(Sound::default(), true);
        player.open(&a, 0.0, true);
        let now = wait(&player, |n| n.at > 0.2);
        assert!(now.playing && now.path.as_deref() == Some(&a));
        assert!((now.length.unwrap() - 30.0).abs() < 0.01);
        let (heard, rate) = player.heard();
        assert_eq!((heard.len(), rate), (SAMPLES, RATE));
        assert!(heard.iter().any(|s| s[0] > 0.4));

        player.play(false);
        let now = wait(&player, |n| !n.playing);
        thread::sleep(Duration::from_millis(100));
        assert!((player.now().at - now.at).abs() < 0.001);

        player.set_next([b.clone()]);
        player.seek(29.6);
        player.play(true);
        let now = wait(&player, |n| n.at > 29.0);
        assert!(now.at < 30.0 && now.number == 1);
        let now = wait(&player, |n| n.number == 2);
        assert!(now.at < 0.2 && now.path.as_deref() == Some(&b), "{now:?}");
        let now = wait(&player, |n| n.ended);
        assert!(!now.playing && (now.at - 0.5).abs() < 0.02, "{now:?}");
        player.play(true);
        wait(&player, |n| n.playing && n.at < 0.4);

        player.open(dir.join("none.wav"), 0.0, true);
        let now = wait(&player, |n| n.error.is_some());
        assert_eq!(now.number, 3);
        // A file that cannot be played is skipped.
        player.open(dir.join("none.wav"), 0.0, true);
        player.set_next([b.clone()]);
        let now = wait(&player, |n| n.number == 5 && n.playing && n.at > 0.1);
        assert!(now.error.is_none() && now.skipped.unwrap().0.ends_with("none.wav"));
        fs::write(&a, "this is no music").unwrap();
        player.open(&a, 0.0, true);
        wait(&player, |n| n.number == 6 && n.error.is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    /// The tone goes through zero, so any missing or repeated sample would show as a jump.
    #[test]
    fn seeking_is_exact() {
        let dir = folder("seek");
        let path = dir.join("a.wav");
        wav(&path, 441.0, 44_100, 5.0);
        let mut track = Track::open(&path).unwrap();
        for at in [0.0, 1.0, 1.0025, 3.21, 0.5] {
            track.seek(at).unwrap();
            let mut out = Vec::new();
            track.read(&mut out).unwrap();
            let expected = (at * 441.0 * std::f64::consts::TAU).sin() as f32 * 16000.0 / 32768.0;
            assert!(
                (out[0][0] - expected).abs() < 0.04,
                "{at}: {} {expected}",
                out[0][0]
            );
        }
        let mut out = Vec::new();
        track.seek(4.5).unwrap();
        while track.read(&mut out).unwrap() {}
        assert_eq!(out.len(), 22_050);
        fs::remove_dir_all(dir).unwrap();
    }
}
