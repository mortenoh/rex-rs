//! Tests the emulator block the way a person uses it, with a minimal console.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};
use rex_game::Pad;
use rex_game::pads::{DOWN, EAST, HOME, RIGHT, SOUTH, simulate};

use crate::{Button, Console, Info, Screen};

/// Exposes the buttons it received in the last frame through its memory.
struct Toy {
    pads: [u8; 2],
    /// Makes every frame different.
    count: u8,
    /// How often A was held.
    score: u8,
    all: [u8; 3],
}
crate::state::state!(Toy {
    pads,
    count,
    score,
    all
});

const fn button(name: &'static str, bit: u32, keys: &'static [&'static str]) -> Button {
    Button { name, bit, keys }
}

const A: u8 = 1;
const B: u8 = 2;
const TO_THE_LEFT: u8 = 4;
const TO_THE_RIGHT: u8 = 8;

impl Console for Toy {
    const INFO: Info = Info {
        id: "test.toy",
        name: "Toy",
        folder: "rex-toy-test",
        extensions: &["toy"],
        frames: 60.0,
        buttons: &[
            button("a", A as u32, &["key_x"]),
            button("b", B as u32, &["key_z"]),
            button("left", TO_THE_LEFT as u32, &["arrow_left"]),
            button("right", TO_THE_RIGHT as u32, &["arrow_right"]),
        ],
        never_both: &[(TO_THE_LEFT | TO_THE_RIGHT) as u32],
        help: "x A  z B",
    };

    fn load(game: &[u8]) -> Result<Self, String> {
        match game {
            b"bad" => Err("this game is broken".into()),
            _ => Ok(Self {
                pads: [0; 2],
                count: 0,
                score: 0,
                all: [0; 3],
            }),
        }
    }
    fn set_rate(&mut self, _: f64) {}
    fn frame(&mut self, pads: [u32; 2], sound: &mut Vec<[f32; 2]>) {
        self.pads = pads.map(|p| p as u8);
        self.count = self.count.wrapping_add(1);
        self.score = self.score.wrapping_add(self.pads[0] & A);
        self.all = [self.pads[0], self.pads[1], self.score];
        sound.extend([[0.0; 2]; 800]);
    }
    fn screen(&self) -> Screen {
        let mut screen = Screen::new(2, 2, 1.0);
        screen.rgb[0] = self.count;
        screen
    }
    fn memory(&self) -> &[u8] {
        &self.all
    }
    fn state(&mut self) -> Option<&mut dyn crate::state::State> {
        Some(self)
    }
}

/// Tests run one at a time because they share the simulated controllers.
struct Test {
    rex: Rex,
    dir: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Test {
    fn new() -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        simulate(Some(Default::default()));
        let dir = env::temp_dir().join(format!("rex-toys-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        for name in ["Ant", "Bee", "Cat", "Dog"] {
            fs::write(dir.join(format!("{name}.toy")), name).unwrap();
        }
        fs::write(dir.join("Rotten.toy"), "bad").unwrap();
        forget_states();
        Self {
            rex: Rex::start(crate::plugin::<Toy>()),
            dir,
            _alone: alone,
        }
    }

    fn open(&self) -> Pane {
        let options = json!({"roms": self.dir, "mute": true});
        let pane = self.rex.open("test.toy", options);
        pane.wait_for("5 of 5 games");
        pane
    }
}

/// Removes only what these tests have saved.
fn forget_states() {
    for name in ["Ant", "Bee"] {
        let file = crate::library::state_file("rex-toy-test", name);
        let _ = fs::remove_file(&file);
        for dir in file.ancestors().skip(1).take(2) {
            // Fails if anything else is in there.
            let _ = fs::remove_dir(dir);
        }
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        forget_states();
    }
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

fn frames(pane: &Pane) -> u64 {
    status(pane)["frames"].as_u64().unwrap()
}

fn plays(pane: &Pane, game: &str) {
    pane.wait(|p| status(p)["game"] == game && frames(p) > 2);
}

/// Waits until the game receives exactly these buttons.
fn gets(pane: &Pane, player_1: u8, player_2: u8) {
    pane.wait(|p| {
        let memory = p.call("memory", json!({"from": 0, "count": 2}));
        memory.unwrap()["bytes"] == json!([player_1, player_2])
    });
}

#[test]
fn a_game_is_found_and_played_with_the_keyboard() {
    let test = Test::new();
    let pane = test.open();
    for key in ["d", "o"] {
        pane.key(key);
    }
    pane.wait_for("1 of 5 games");
    // Escape clears the search.
    pane.key("escape");
    pane.wait_for("5 of 5 games");
    pane.key("d");
    pane.wait_for("1 of 5 games");
    pane.key("enter");
    plays(&pane, "Dog");
    pane.hold("x");
    pane.hold("arrow_right");
    gets(&pane, A | TO_THE_RIGHT, 0);
    // The button stays pressed for as long as the key is held.
    sleep(Duration::from_millis(400));
    gets(&pane, A | TO_THE_RIGHT, 0);
    // Impossible on a real controller, and it breaks games.
    pane.hold("arrow_left");
    gets(&pane, A, 0);
    for key in ["x", "arrow_left", "arrow_right"] {
        pane.release(key);
    }
    gets(&pane, 0, 0);
    pane.hold("x");
    gets(&pane, A, 0);
    pane.focus(false);
    gets(&pane, 0, 0);
    pane.key("escape");
    pane.wait_for("of 5 games");
}

#[test]
fn a_game_is_chosen_with_the_mouse() {
    let test = Test::new();
    let pane = test.open();
    pane.click(5, 4);
    pane.click(5, 5);
    sleep(Duration::from_millis(100));
    assert_eq!(status(&pane)["game"], Value::Null);
    pane.click(5, 5);
    plays(&pane, "Cat");
    pane.key("escape");
    pane.wait_for("of 5 games");
    pane.click(5, 7);
    pane.click(5, 7);
    pane.wait_for("this game is broken");
}

#[test]
fn a_controller_works_in_the_list_and_in_the_game() {
    let test = Test::new();
    let hold = |pads: [u16; 2]| {
        simulate(Some(pads.map(|buttons| Pad {
            buttons,
            ..Pad::default()
        })))
    };
    hold([0, 0]);
    let pane = test.open();
    pane.focus(true);
    pane.wait_for("Simulated Pad");
    hold([DOWN, 0]);
    sleep(Duration::from_millis(100));
    hold([0, 0]);
    sleep(Duration::from_millis(100));
    hold([SOUTH, 0]);
    plays(&pane, "Bee");
    // The button press that started the game must not reach the game.
    gets(&pane, 0, 0);
    hold([0, 0]);
    sleep(Duration::from_millis(100));
    hold([RIGHT | SOUTH, EAST]);
    gets(&pane, TO_THE_RIGHT | A, A);
    pane.hold("z");
    gets(&pane, TO_THE_RIGHT | A | B, A);
    pane.release("z");
    // Only the focused pane receives controller input.
    pane.focus(false);
    gets(&pane, 0, 0);
    pane.focus(true);
    gets(&pane, TO_THE_RIGHT | A, A);
    hold([HOME, 0]);
    pane.wait_for("of 5 games");
}

#[test]
fn a_closed_pane_is_silent_and_goes_on_when_it_is_back() {
    let test = Test::new();
    let pane = test.open();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    for (away, back) in [
        (Pane::close as fn(&Pane), Pane::undo_close as fn(&Pane)),
        (Pane::hide, Pane::view),
    ] {
        away(&pane);
        pane.wait(|p| status(p)["paused"] == true);
        let before = frames(&pane);
        sleep(Duration::from_millis(200));
        let after = status(&pane);
        assert_eq!(after["frames"], before);
        assert_eq!(after["sound"]["device"], Value::Null);
        back(&pane);
        pane.wait(|p| frames(p) > before + 10);
        assert!(frames(&pane) < before + 120, "it ran on in secret");
    }
    // A game paused by the user stays paused.
    pane.key("space");
    pane.wait_for("paused");
    pane.close();
    pane.undo_close();
    let before = frames(&pane);
    sleep(Duration::from_millis(200));
    assert_eq!(frames(&pane), before);
}

#[test]
fn a_game_keeps_its_pace_when_the_app_is_slow() {
    let test = Test::new();
    let pane = test.open();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    pane.stall(true);
    let before = frames(&pane);
    sleep(Duration::from_secs(1));
    let ran = frames(&pane) - before;
    assert!((40..=80).contains(&ran), "{ran} frames in a second");
    pane.stall(false);
    let drawn = pane.drawings();
    pane.wait(|p| p.drawings() > drawn + 5);
}

fn score(pane: &Pane) -> u64 {
    let memory = pane.call("memory", json!({"from": 2, "count": 1})).unwrap();
    memory["bytes"][0].as_u64().unwrap()
}

/// Holds A for this many frames.
fn earn(pane: &Pane, points: u64) {
    let wanted = score(pane) + points;
    pane.call("press", json!({"buttons": ["a"], "frames": points}))
        .unwrap();
    pane.wait(|p| score(p) == wanted);
}

#[test]
fn a_state_is_saved_and_loaded_and_both_can_be_undone() {
    let test = Test::new();
    let pane = test.open();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    pane.key("l");
    pane.wait_for("no saved state yet");
    pane.key("u");
    pane.wait_for("nothing to undo");
    earn(&pane, 5);
    pane.key("k");
    pane.wait_for("state saved");
    earn(&pane, 4);
    pane.key("l");
    pane.wait_for("state loaded");
    pane.wait(|p| score(p) == 5);
    pane.key("u");
    pane.wait_for("back to before the load");
    pane.wait(|p| score(p) == 9);

    // A save by mistake.
    pane.call("save", json!({})).unwrap();
    let undone = pane.call("undo", json!({})).unwrap();
    assert_eq!(undone["undone"], "save");
    assert!(pane.call("undo", json!({})).is_err());

    // It is still there after the game was left, also while it is paused.
    pane.key("escape");
    pane.wait_for("of 5 games");
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    pane.key("space");
    pane.wait_for("paused");
    pane.key("l");
    pane.wait(|p| score(p) == 5);

    // Undoing the first save removes it, and other games have their own.
    pane.call("play", json!({"name": "bee"})).unwrap();
    plays(&pane, "Bee");
    assert!(pane.call("load", json!({})).is_err());
    pane.call("save", json!({})).unwrap();
    pane.call("undo", json!({})).unwrap();
    assert!(pane.call("load", json!({})).is_err());
}

#[test]
fn a_state_of_another_game_with_the_same_name_is_refused() {
    let test = Test::new();
    let pane = test.open();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    pane.call("save", json!({})).unwrap();
    fs::write(test.dir.join("Ant.toy"), "a new version").unwrap();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    earn(&pane, 3);
    pane.key("l");
    pane.wait_for("another version of this game");
    assert_eq!(score(&pane), 3);
}

#[test]
fn a_held_key_or_trigger_rewinds() {
    let test = Test::new();
    let pane = test.open();
    pane.call("play", json!({"name": "ant"})).unwrap();
    plays(&pane, "Ant");
    earn(&pane, 10);
    sleep(Duration::from_millis(300));
    // Once the block has seen a release, it holds keys until they are released.
    pane.key("j");
    pane.hold("b");
    pane.wait_for("going back in time");
    pane.wait(|p| score(p) < 5);
    pane.release("b");
    // The game goes on from there.
    let before = frames(&pane);
    pane.wait(|p| frames(p) > before + 20);
    let now = score(&pane);
    assert!(now < 5, "{now}");
    earn(&pane, 20);
    sleep(Duration::from_millis(300));
    let pad = |buttons| {
        let pad = Pad {
            buttons,
            ..Pad::default()
        };
        simulate(Some([pad, Pad::default()]));
    };
    pane.focus(true);
    pad(rex_game::pads::L2);
    pane.wait(|p| score(p) < now + 15);
    pad(0);
    // Back to the start, where it stops.
    let back = pane.call("rewind", json!({"seconds": 1000})).unwrap();
    assert!(back["seconds"].as_f64().unwrap() > 0.2, "{back}");
    pane.wait(|p| score(p) == 0);
}
