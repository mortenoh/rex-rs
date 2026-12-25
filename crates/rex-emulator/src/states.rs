//! Checks the saved states of an emulator with real games:
//!
//! `rex-snes states FOLDER [WORDS [EVERY]]`
//!
//! Plays every game with random buttons. Several times it saves the state, loads it into
//! another console that has only just been switched on, and plays on with both. If the picture, the sound
//! or the state differs afterwards, something is missing from the state. Every second time it
//! uses the shorter state for going back in time, which has no picture, and it finally goes
//! back over all of the last frames.

use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use rex_state::{load, note, recall, save};

use crate::rewind::{EVERY, Rewind};
use crate::{Console, library};

/// When to save, in frames.
const SAVES: [u32; 4] = [200, 330, 661, 800];
/// How long both consoles play on.
const ON: u32 = 60;
/// How many frames to go back over in the end.
const BACK: u32 = 240;
/// How long the second console runs before it loads the state, so that it is somewhere else.
const ELSEWHERE: u32 = 5;
const RATE: f64 = 48_000.0;

/// Holds random buttons, each time for a while.
struct Player {
    seed: u64,
    held: u32,
    left: u32,
}

impl Player {
    fn pads<C: Console>(&mut self) -> [u32; 2] {
        if self.left == 0 {
            // xorshift
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            let buttons = C::INFO.buttons;
            let bit = buttons[(self.seed >> 8) as usize % buttons.len()].bit;
            self.held = if self.seed & 3 == 0 { 0 } else { bit };
            self.left = 4 + (self.seed >> 32) as u32 % 24;
        }
        self.left -= 1;
        [self.held, 0]
    }
}

/// Returns the memory for going back, in bytes per second.
fn check<C: Console>(path: &Path) -> Result<f64, String> {
    let rom = library::load(path, C::INFO.extensions)?;
    let new = || -> Result<C, String> {
        let mut console = C::load(&rom).map_err(|e| format!("- {e}"))?;
        console.set_rate(RATE);
        Ok(console)
    };
    let mut first = new()?;
    let mut player = Player {
        seed: 0x9e37_79b9_7f4a_7c15,
        held: 0,
        left: 0,
    };
    let mut frame = 0;
    for (round, at) in SAVES.into_iter().enumerate() {
        let brief = round % 2 == 1;
        let mut sound = Vec::new();
        while frame < at {
            sound.clear();
            first.frame(player.pads::<C>(), &mut sound);
            frame += 1;
        }
        let saved = save(first.state().ok_or("cannot save states")?, &rom);
        let mut second = new()?;
        for _ in 0..ELSEWHERE {
            second.frame([0; 2], &mut Vec::new());
        }
        let state = second.state().ok_or("cannot save states")?;
        if brief {
            let mut noted = Vec::new();
            note(first.state().ok_or("cannot save states")?, &mut noted);
            if !recall(state, &noted) {
                return Err(format!("frame {at}: the short state does not fit"));
            }
        } else {
            load(state, &rom, &saved).map_err(|e| format!("frame {at}: {e}"))?;
        }
        for later in 0..ON {
            let pads = player.pads::<C>();
            let mut sounds = [Vec::new(), Vec::new()];
            first.frame(pads, &mut sounds[0]);
            second.frame(pads, &mut sounds[1]);
            frame += 1;
            // The first picture may have begun before the state was made.
            let what = if (later > 0 || !brief) && first.screen().rgb != second.screen().rgb {
                "picture"
            } else if sounds[0] != sounds[1] {
                "sound"
            } else {
                continue;
            };
            return Err(format!(
                "saved at frame {at}, another {what} {later} frames later"
            ));
        }
        let [a, b] = [&mut first, &mut second].map(|c| c.state().map(|s| save(s, &rom)));
        if a != b {
            return Err(format!("saved at frame {at}, another state in the end"));
        }
    }
    let mut rewind = Rewind::default();
    let mut noted = Vec::new();
    for later in 0..BACK {
        first.frame(player.pads::<C>(), &mut Vec::new());
        let state = first.state().ok_or("cannot save states")?;
        rewind.remember(state);
        if later == EVERY - 1 {
            note(state, &mut noted);
        }
    }
    let bytes = rewind.size().1;
    let state = first.state().ok_or("cannot save states")?;
    let states = (BACK / EVERY - 1) as usize;
    let done = rewind.back(state, states + 9);
    let mut there = Vec::new();
    note(state, &mut there);
    if done != states || there != noted {
        return Err("going back leads somewhere else".into());
    }
    Ok(bytes as f64 * C::INFO.frames / f64::from(BACK))
}

/// Checks the games whose names contain the words, or only every so many of them, and prints
/// those with a problem.
pub fn run<C: Console>(args: &[String]) {
    let Some(folder) = args.first() else {
        eprintln!("usage: states FOLDER [WORDS [EVERY]]");
        return;
    };
    let words = args.get(1).cloned().unwrap_or_default().to_lowercase();
    let mut games = match library::find(Path::new(folder), C::INFO.extensions) {
        Ok(games) => games,
        Err(e) => return eprintln!("{e}"),
    };
    games.retain(|g| g.name.to_lowercase().contains(&words));
    let every = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(1);
    let games: Vec<_> = games.into_iter().step_by(every.max(1)).collect();
    panic::set_hook(Box::new(|_| {}));
    let [next, bad, unsupported, most, all] = [(); 5].map(|()| AtomicUsize::new(0));
    let threads = thread::available_parallelism().map_or(4, |n| n.get() * 2 / 3);
    thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                while let Some(game) = games.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let done = panic::catch_unwind(AssertUnwindSafe(|| check::<C>(&game.path)));
                    let problem = match done {
                        Ok(Ok(bytes)) => {
                            most.fetch_max(bytes as usize, Ordering::Relaxed);
                            all.fetch_add(bytes as usize, Ordering::Relaxed);
                            continue;
                        }
                        Ok(Err(e)) => e,
                        Err(_) => "crashed".into(),
                    };
                    // A dash marks games that the emulator does not run at all.
                    if problem.starts_with("- ") {
                        unsupported.fetch_add(1, Ordering::Relaxed);
                    } else {
                        bad.fetch_add(1, Ordering::Relaxed);
                        println!("{}: {problem}", game.name);
                    }
                }
            });
        }
    });
    let [bad, unsupported, most, all] = [bad, unsupported, most, all].map(AtomicUsize::into_inner);
    println!(
        "{} games: {} continue in the same way, {bad} do not, {unsupported} do not run",
        games.len(),
        games.len() - bad - unsupported,
    );
    println!(
        "Going back takes {} KB per second on average, and {} KB at most",
        all / (games.len() - bad - unsupported).max(1) / 1024,
        most / 1024
    );
}
