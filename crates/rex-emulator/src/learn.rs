//! Learns its way into every game of a folder, one after another, without
//! knowing anything of their rules:
//!
//! `rex-nes learn FOLDER OUT SECONDS [WORDS]`
//!
//! What counts is to see something new. The search keeps the first run to each
//! picture, made so coarse that only a real change makes another one. A round
//! begins at a picture that was tried little, presses buttons at random, and
//! remembers what it comes to. For each game OUT gets a file with the buttons
//! of the run that went through the most new pictures, which the block can play
//! with `restart`, and a line in `games.jsonl`. Games that are there already
//! are left out, but for those that came out another way on the full console,
//! so that the program can go on where it was stopped. When a processor stops,
//! which is mostly a fault of the emulator, the run to there is kept as well.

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

/// Frames between two looks at the picture.
const LOOK: u32 = 12;
/// More pictures than this take too much memory.
const MOST: usize = 5000;
/// The longest run, five minutes of the game.
const LONGEST: u64 = 18_000;

/// A console that can play many games at once, and quickly.
pub trait Learner: Console + Clone + Send + Sync {
    /// What can be left out, the picture and the sound, the quickest first.
    const LEAVES: &'static [(bool, bool)];

    /// Does not work out the picture, or the sound, until told otherwise.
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
    /// So many pictures were new when this run came to them.
    news: u32,
}

impl<C: Learner> Run<C> {
    fn hold(&mut self, buttons: u32, frames: u32, (quick, silent): (bool, bool)) {
        let mut sound = Vec::new();
        for left in (0..frames).rev() {
            // Only the picture that is looked at has to be drawn.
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

    /// The picture as 8 by 8 fields of four shades.
    fn look(&self) -> u128 {
        let screen = self.console.screen();
        let (width, height) = (screen.width, screen.height);
        let mut sums = [0u64; 64];
        for (i, rgb) in screen.rgb.as_chunks::<3>().0.iter().enumerate() {
            let [r, g, b] = rgb.map(u64::from);
            sums[i / width * 8 / height * 8 + i % width * 8 / width] += r * 3 + g * 6 + b;
        }
        let all = (width * height / 64) as u64 * 2550 / 4 + 1;
        // Dark games would have one shade only.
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

    /// Mostly a direction with or without a button, now and then Start.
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

/// Remembers a picture that nobody has seen.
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
    // The last ones are the furthest, and get half of the rounds.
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

/// Nothing if the game stops before its first picture.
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

/// The run once more with all of the console.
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

/// The program: the folder of games, that for what is learned, the seconds for
/// each game, and words that its name has.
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
            // Without a picture some games go another way, those with a chip
            // that counts lines above all, and without sound those that play
            // samples. A short try tells what can be left out.
            let short = time / 8;
            let mut quick = C::LEAVES
                .iter()
                .copied()
                .find(|q| learn(&console, *q, short).is_some_and(|l| agrees(&console, &l.best)))
                .unwrap_or((false, false));
            let none = "the processor stops before the first picture";
            let mut l = learn(&console, quick, time).ok_or(none)?;
            let mut same = agrees(&console, &l.best);
            // What was good for a short while may still go wrong later.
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
