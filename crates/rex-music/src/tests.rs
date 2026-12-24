//! Uses the block the way a person does. No test makes any sound.

use std::path::{Path, PathBuf};
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};

use crate::plugin;

/// Writes a WAV file with a tone.
fn wav(path: &Path, hertz: f64, seconds: f64) {
    let count = (8000.0 * seconds) as u32;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + count * 2).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
    bytes.extend((count * 2).to_le_bytes());
    for i in 0..count {
        let v = (f64::from(i) / 8000.0 * hertz * std::f64::consts::TAU).sin();
        bytes.extend(((v * 16000.0) as i16).to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("rex-music-{name}-{}", process::id()));
        fs::create_dir_all(dir.join("Album")).unwrap();
        wav(&dir.join("Album/2 Two.wav"), 440.0, 30.0);
        wav(&dir.join("Album/10 Ten.wav"), 880.0, 30.0);
        wav(&dir.join("One.wav"), 660.0, 30.0);
        fs::write(dir.join("notes.txt"), "no music").unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

fn plays(pane: &Pane, name: &str) {
    pane.wait(|p| {
        let s = status(p);
        s["current"] == name && s["playing"] == true && s["at"].as_f64().unwrap() > 0.0
    });
}

#[test]
fn a_person_plays_a_folder() {
    let (rex, dir) = (Rex::start(plugin()), Temp::new("person"));
    let pane = rex.open("demo.rust.music", json!({"path": dir.0, "mute": true}));
    pane.wait_for("3 files");
    assert_eq!(status(&pane)["playing"], false, "it starts silent");
    let text = pane.text();
    let at = |name: &str| text.find(name).unwrap();
    assert!(at("2 Two") < at("10 Ten") && at("10 Ten") < at("One"));

    pane.key("enter");
    plays(&pane, "Album/2 Two.wav");
    pane.wait_for("1 of 3");
    pane.wait_for("▶ Album/2 Two.wav");
    pane.wait(|p| status(p)["level"].as_f64().unwrap() > 0.5);
    pane.key("n");
    plays(&pane, "Album/10 Ten.wav");
    pane.key("arrow_right");
    pane.wait(|p| status(p)["at"].as_f64().unwrap() > 5.0);
    // Back goes to the start first, and then to the file before.
    pane.key("b");
    pane.wait(|p| status(p)["at"].as_f64().unwrap() < 2.0);
    assert_eq!(status(&pane)["current"], "Album/10 Ten.wav");
    pane.key("b");
    plays(&pane, "Album/2 Two.wav");

    // A click in the middle of the bar goes to the middle of the file.
    pane.click(40, 2);
    pane.wait(|p| (13.0..18.0).contains(&status(p)["at"].as_f64().unwrap()));
    pane.key("space");
    pane.wait(|p| status(p)["playing"] == false);
    pane.key("/");
    pane.wait_for("Search: _");
    pane.key("o");
    pane.key("n");
    pane.key("e");
    pane.wait_for("1 found");
    pane.key("enter");
    plays(&pane, "One.wav");

    for (key, text) in [("s", "shuffle"), ("r", "repeat all"), ("m", "muted")] {
        pane.key(key);
        pane.wait_for(text);
    }
    pane.key("m");
    pane.wait_for("volume 50");
    pane.key("+");
    pane.wait_for("volume 55");
}

#[test]
fn it_goes_on_in_another_tab_but_not_after_closing() {
    let (rex, dir) = (Rex::start(plugin()), Temp::new("closing"));
    let pane = rex.open(
        "demo.rust.music",
        json!({"path": dir.0.join("One.wav"), "play": true, "mute": true}),
    );
    plays(&pane, "One.wav");
    pane.hide();
    let at = || status(&pane)["at"].as_f64().unwrap();
    let before = at();
    pane.wait(|_| at() > before + 0.3);
    pane.view();
    pane.close();
    pane.wait(|p| status(p)["playing"] == false);
    pane.undo_close();
    pane.wait(|p| status(p)["playing"] == true);

    pane.call("seek", json!({"seconds": 21})).unwrap();
    pane.wait(|_| at() > 21.0);
    rex.restart();
    pane.wait(|p| status(p)["current"] == "One.wav");
    let after = status(&pane);
    assert_eq!(
        (&after["playing"], &after["at"]),
        (&json!(false), &json!(20.0))
    );
}

#[test]
fn scripts_can_control_it() {
    let (rex, dir) = (Rex::start(plugin()), Temp::new("script"));
    fs::write(dir.0.join("Album/3 Broken.wav"), "no music").unwrap();
    let pane = rex.open("demo.rust.music", json!({"path": dir.0, "mute": true}));
    pane.wait_for("4 files");
    pane.call("play", json!({"name": "two", "at": 29.8}))
        .unwrap();
    // The broken file is skipped.
    plays(&pane, "Album/10 Ten.wav");
    pane.wait_for("Skipped 3 Broken.wav");
    let error = pane.call("play", json!({"name": "nothing"})).unwrap_err();
    assert!(error.contains("nothing"), "{error}");
    pane.call("set", json!({"volume": 20, "repeat": "one"}))
        .unwrap();
    pane.call("seek", json!({"seconds": 29.8})).unwrap();
    pane.wait(|p| (0.01..5.0).contains(&status(p)["at"].as_f64().unwrap()));
    assert_eq!(status(&pane)["current"], "Album/10 Ten.wav");
    pane.call("pause", json!({"paused": true})).unwrap();
    pane.wait(|p| status(p)["playing"] == false);
    pane.call("open", json!({"path": "/none"})).unwrap();
    pane.wait_for("No such file");
}
