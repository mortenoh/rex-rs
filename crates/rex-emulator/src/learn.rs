//! Explores every game in a folder automatically, without any knowledge of its rules:
//!
//! `rex-nes learn FOLDER OUT SECONDS [WORDS]`
//!
//! The goal is to reach screens that have not been seen before. The search keeps the
//! first run that reached each screen, reduced so far that only real changes count.
//! Each round starts from a rarely tried screen, presses random buttons and records
//! where that leads.
//!
//! For each game, OUT receives a file with the inputs of the run that discovered the
//! most screens, which the block can replay with `restart`, and a line in
//! `games.jsonl`. The search can be interrupted and resumed: finished games are
//! skipped, unless their run ended differently when replayed with full emulation. If
//! the CPU halts, which usually means an emulator bug, the run up to that point is
//! saved too.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use crate::{Console, library};

/// Frames between two checks of the screen.
const LOOK: u32 = 12;
/// Limits memory use.
const MOST: usize = 5000;
/// The longest run: five minutes of game time.
const LONGEST: u64 = 18_000;

/// A console that can run many copies of a game at high speed.
pub trait Learner: Console + Clone + Send + Sync {
    /// Combinations of video and sound that can be skipped, fastest first.
    const LEAVES: &'static [(bool, bool)];

    /// Skips the emulation of video, sound or both, until called again.
    fn leave_out(&mut self, picture: bool, sound: bool);
}

struct Way {
    buttons: u32,
    frames: u32,
    before: Option<Arc<Way>>,
}

#[derive(Clone)]
struct Run<C> {
    console: C,
    frames: u64,
    way: Option<Arc<Way>>,
    /// The number of new screens this run had discovered.
    news: u32,
}

impl<C: Learner> Run<C> {
    fn hold(&mut self, buttons: u32, frames: u32, (quick, silent): (bool, bool)) {
        let mut sound = Vec::new();
        for left in (0..frames).rev() {
            // Only frames that are checked need to be drawn.
            self.console.leave_out(quick && left > 0, silent);
            self.console.frame([buttons, 0], &mut sound);
            sound.clear();
        }
        self.frames += u64::from(frames);
        self.way = Some(Arc::new(Way {
            buttons,
            frames,
            before: self.way.take(),
        }));
    }

    fn steps(&self) -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = Vec::new();
        let mut at = &self.way;
        while let Some(w) = at {
            match out.last_mut() {
                Some(last) if last.0 == w.buttons => last.1 += w.frames,
                _ => out.push((w.buttons, w.frames)),
            }
            at = &w.before;
        }
        out.reverse();
        out
    }

    /// The screen reduced to 8 by 8 areas with four shades each.
    fn look(&self) -> u128 {
        let screen = self.console.screen();
        let (width, height) = (screen.width, screen.height);
        let mut sums = [0u64; 64];
        for (i, rgb) in screen.rgb.as_chunks::<3>().0.iter().enumerate() {
            let [r, g, b] = rgb.map(u64::from);
            sums[i / width * 8 / height * 8 + i % width * 8 / width] += r * 3 + g * 6 + b;
        }
        let all = (width * height / 64) as u64 * 2550 / 4 + 1;
        // Otherwise dark games would have a single shade.
        sums.iter()
            .fold(0, |seen, s| seen << 2 | u128::from((s * 2 / all).min(3)))
    }
}

struct Spot<C> {
    run: Arc<Run<C>>,
    tried: u32,
}

struct Known<C> {
    seen: HashSet<u128>,
    spots: Vec<Spot<C>>,
    stopped: Option<Run<C>>,
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }

    /// Mostly a direction with or without a button, and occasionally Start.
    fn buttons<C: Console>(&mut self) -> u32 {
        let named = |name| {
            let mut all = C::INFO.buttons.iter();
            all.find(|b| b.name == name).map_or(0, |b| b.bit)
        };
        match self.below(40) {
            0 | 1 => return named("start"),
            2 => return named("select"),
            _ => {}
        }
        let ways = ["right", "right", "right", "left", "up", "down", "", ""];
        let way = named(ways[self.below(ways.len())]);
        let others = ["start", "select", "right", "left", "up", "down"];
        let press: Vec<_> = C::INFO
            .buttons
            .iter()
            .filter(|b| !others.contains(&b.name))
            .map(|b| b.bit)
            .collect();
        let count = [0, 0, 1, 1, 1, 2][self.below(6)];
        (0..count).fold(way, |all, _| all | press[self.below(press.len())])
    }
}

/// Stores a screen that has not been seen before.
fn note<C: Learner>(run: &mut Run<C>, known: &Mutex<Known<C>>) {
    let look = run.look();
    let mut known = known.lock().unwrap();
    if run.console.stopped() {
        known.stopped.get_or_insert_with(|| run.clone());
        return;
    }
    if known.seen.contains(&look) || known.spots.len() >= MOST {
        return;
    }
    run.news += 1;
    known.seen.insert(look);
    known.spots.push(Spot {
        run: Arc::new(run.clone()),
        tried: 0,
    });
}

fn pick<C: Learner>(known: &Mutex<Known<C>>, dice: &mut Dice) -> Run<C> {
    let mut known = known.lock().unwrap();
    let count = known.spots.len();
    // The latest screens are the furthest into the game and get half of the rounds.
    let from = if dice.below(2) == 0 {
        count - count.div_ceil(8)
    } else {
        0
    };
    let some = (0..6).map(|_| from + dice.below(count - from));
    let at = some.min_by_key(|i| known.spots[*i].tried).unwrap();
    known.spots[at].tried += 1;
    let run = known.spots[at].run.clone();
    drop(known);
    (*run).clone()
}

struct Learned<C> {
    pictures: usize,
    rounds: u64,
    frames: u64,
    best: Run<C>,
    stopped: Option<Run<C>>,
}

/// Returns `None` if the game stops before its first screen.
fn learn<C: Learner>(console: &C, quick: (bool, bool), time: Duration) -> Option<Learned<C>> {
    let threads = thread::available_parallelism()
        .map_or(4, |n| n.get() - 2)
        .max(1);
    let (rounds, frames) = (AtomicU64::new(0), AtomicU64::new(0));
    let known = Mutex::new(Known {
        seen: HashSet::new(),
        spots: Vec::new(),
        stopped: None,
    });
    let mut first = Run {
        console: console.clone(),
        frames: 0,
        way: None,
        news: 0,
    };
    first.hold(0, 60, quick);
    note(&mut first, &known);
    if first.console.stopped() {
        return None;
    }
    let end = Instant::now() + time;
    thread::scope(|s| {
        for t in 0..threads {
            let (known, rounds, frames) = (&known, &rounds, &frames);
            s.spawn(move || {
                let mut dice = Dice(0x9e37_79b9_7f4a_7c15 ^ (t as u64 + 1) << 32);
                while Instant::now() < end {
                    rounds.fetch_add(1, Ordering::Relaxed);
                    let mut run = pick(known, &mut dice);
                    for _ in 0..4 + dice.below(12) {
                        if run.frames > LONGEST || run.console.stopped() {
                            break;
                        }
                        let buttons = dice.buttons::<C>();
                        for _ in 0..1 + dice.below(4) {
                            run.hold(buttons, LOOK, quick);
                            frames.fetch_add(u64::from(LOOK), Ordering::Relaxed);
                            note(&mut run, known);
                        }
                    }
                }
            });
        }
    });
    let known = known.into_inner().unwrap();
    let best = known.spots.iter().max_by_key(|s| s.run.news)?;
    Some(Learned {
        pictures: known.spots.len(),
        rounds: rounds.into_inner(),
        frames: frames.into_inner(),
        best: (*best.run).clone(),
        stopped: known.stopped,
    })
}

/// Replays the run with full emulation.
fn agrees<C: Learner>(console: &C, run: &Run<C>) -> bool {
    let (mut full, mut sound) = (console.clone(), Vec::new());
    full.leave_out(false, false);
    for (buttons, frames) in run.steps() {
        for _ in 0..frames {
            full.frame([buttons, 0], &mut sound);
            sound.clear();
        }
    }
    full.memory() == run.console.memory()
}

fn json<C: Learner>(run: &Run<C>) -> String {
    let mut out = String::from("{\"steps\":[");
    for (i, (buttons, frames)) in run.steps().iter().enumerate() {
        let held: Vec<_> = C::INFO
            .buttons
            .iter()
            .filter(|b| buttons & b.bit != 0)
            .map(|b| format!("{:?}", b.name))
            .collect();
        let comma = if i > 0 { "," } else { "" };
        write!(
            out,
            "{comma}{{\"buttons\":[{}],\"frames\":{frames}}}",
            held.join(",")
        )
        .unwrap();
    }
    out + "]}"
}

/// The command line program. Its arguments are the ROM folder, the output folder,
/// the number of seconds per game, and optional words to filter games by name.
pub fn run<C: Learner>(args: &[String]) {
    let [from, out, seconds, words @ ..] = args else {
        eprintln!("use: learn FOLDER OUT SECONDS [WORDS]");
        return;
    };
    let out = Path::new(out);
    let time = Duration::from_secs(seconds.parse().expect("seconds for a game"));
    let words = words.join(" ").to_lowercase();
    let mut games =
        library::find(Path::new(from), C::INFO.extensions).expect("a folder with games");
    games.retain(|g| g.name.to_lowercase().contains(&words));
    fs::create_dir_all(out).expect("a folder for what is learned");
    let list = out.join("games.jsonl");
    let old = fs::read_to_string(&list).unwrap_or_default();
    let mut list = fs::File::options()
        .create(true)
        .append(true)
        .open(list)
        .expect("the list");
    let count = games.len();
    for (i, game) in games.iter().enumerate() {
        let start = format!("{{\"game\":{:?},", game.name);
        let mut lines = old.lines().filter(|l| l.starts_with(&start));
        if lines.any(|l| !l.contains("\"same\":false")) {
            continue;
        }
        let one = panic::catch_unwind(AssertUnwindSafe(|| {
            let bytes = library::load(&game.path, C::INFO.extensions).map_err(|e| e.to_string())?;
            let console = C::load(&bytes)?;
            // Some games behave differently without video, mostly those with a scanline
            // counter, or without sound, if they play samples. A short test shows what
            // can be skipped.
            let short = time / 8;
            let mut quick = C::LEAVES
                .iter()
                .copied()
                .find(|q| learn(&console, *q, short).is_some_and(|l| agrees(&console, &l.best)))
                .unwrap_or((false, false));
            let none = "the processor stops before the first picture";
            let mut l = learn(&console, quick, time).ok_or(none)?;
            let mut same = agrees(&console, &l.best);
            // A run that matched in the short test can still diverge later.
            if !same && quick != (false, false) {
                quick = (false, false);
                l = learn(&console, quick, time).ok_or(none)?;
                same = agrees(&console, &l.best);
            }
            fs::write(out.join(format!("{}.json", game.name)), json(&l.best))
                .map_err(|e| e.to_string())?;
            if let Some(run) = &l.stopped {
                fs::write(out.join(format!("{}.stopped.json", game.name)), json(run))
                    .map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(format!(
                "\"pictures\":{},\"new_on_the_way\":{},\"run\":{},\"rounds\":{},\"frames\":{},\"quick\":[{},{}],\"stopped\":{},\"same\":{same}",
                l.pictures,
                l.best.news,
                l.best.frames,
                l.rounds,
                l.frames,
                quick.0,
                quick.1,
                l.stopped.is_some()
            ))
        }));
        let rest = match one {
            Ok(Ok(rest)) => rest,
            Ok(Err(problem)) => format!("\"problem\":{problem:?}"),
            Err(_) => "\"problem\":\"the emulator panicked\"".into(),
        };
        writeln!(list, "{start}{rest}}}").expect("the list");
        println!("{:3}/{count} {}: {rest}", i + 1, game.name);
    }
    println!("ALL GAMES DONE");
}
