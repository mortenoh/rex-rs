//! Uses the block the way a person and a script do, on a simulated Rex server.

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};

fn open(options: Value) -> (Rex, Pane) {
    let rex = Rex::start(crate::plugin());
    let pane = rex.open("demo.rust.plot", options);
    (rex, pane)
}

fn line(pane: &Pane, row: usize) -> String {
    pane.text().lines().nth(row).unwrap_or_default().to_owned()
}

/// Whether the picture contains any pixel of this color.
fn shows(pane: &Pane, color: [u8; 3]) -> bool {
    let picture = pane.picture();
    picture.is_some_and(|p| p.rgb.chunks(3).any(|c| c == color))
}

const BLUE: [u8; 3] = [0x33, 0x8c, 0xed];
const ORANGE: [u8; 3] = [0xe7, 0x66, 0x24];

#[test]
fn a_script_adds_data_and_the_chart_updates() {
    let (rex, pane) = open(json!({"title": "Training"}));
    pane.wait_for("No data yet");
    assert!(line(&pane, 0).contains("Training"));
    pane.call("add", json!({"series": "loss", "y": [4, 2, 1]}))
        .unwrap();
    pane.wait_for("loss 1");
    pane.wait(|p| shows(p, BLUE) && !shows(p, ORANGE));
    let result = pane.call("add", json!({"series": "accuracy", "y": 0.5}));
    assert_eq!(result.unwrap(), json!({"series": 2, "points": 4}));
    pane.wait(|p| line(p, 1).contains("loss 1   ") && line(p, 1).contains("accuracy 0.5"));
    pane.wait(|p| shows(p, ORANGE));
    // The data survives a restart.
    rex.restart();
    pane.wait_for("accuracy 0.5");
    pane.call("remove", json!({"series": "loss"})).unwrap();
    pane.wait(|p| !p.text().contains("loss"));
    pane.call("remove", json!({})).unwrap();
    pane.wait_for("No data yet");
}

#[test]
fn wrong_data_is_refused_with_a_reason() {
    let (rex, pane) = open(json!({}));
    let fails = |args| pane.call("add", args).unwrap_err();
    assert!(fails(json!({"y": [1, 2], "x": [1]})).contains("x has 1 values, but y has 2"));
    assert!(fails(json!({"why": 1})).contains("why"));
    assert!(pane.call("remove", json!({"series": "none"})).is_err());
    assert!(rex.create("demo.rust.plot", json!({"window": -1})).is_err());
    assert!(rex.create("demo.rust.plot", json!({"keep": 0})).is_err());
}

#[test]
fn the_mouse_and_the_keyboard_show_values() {
    let (_rex, pane) = open(json!({}));
    let y: Vec<_> = (0..=100).map(|x| x * x).collect();
    pane.call("set", json!({"series": "square", "y": y}))
        .unwrap();
    pane.wait_for("square 10,000");
    pane.point(79 / 2, 10);
    pane.wait(|p| !line(p, 1).contains("10,000"));
    let row = line(&pane, 1);
    let words: Vec<_> = row.split_whitespace().collect();
    let number = |i: usize| words[i].replace(',', "").parse::<i64>().unwrap();
    assert_eq!(number(0) * number(0), number(2), "{row}");
    pane.key("arrow_right");
    let next = format!("{}   square", number(0) + 1);
    pane.wait_for(&next);
    // Outside the plot there is nothing to show.
    pane.point(0, 0);
    pane.wait_for("square 10,000");
    pane.scroll(-3, 40, 10);
    pane.wait(|p| !p.text().lines().nth(22).unwrap().contains("100"));
    pane.key("0");
    pane.wait(|p| p.text().lines().nth(22).unwrap().contains("100"));
}

#[test]
fn the_table_has_every_value() {
    let (_rex, pane) = open(json!({}));
    let data = json!({"series": "people", "kind": "bar", "x": ["Oslo", "Bergen"], "y": [709_000, 289_000]});
    pane.call("add", data).unwrap();
    pane.wait_for("Bergen");
    pane.key("t");
    pane.wait_for("709,000");
    assert!(line(&pane, 3).contains("Bergen") && line(&pane, 3).contains("289,000"));
    pane.wait(|p| p.picture().is_none());
    pane.key("t");
    pane.wait(|p| shows(p, BLUE));
}
