//! Uses the block the way a person and a script do, on a simulated Rex server.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};
use rex_draw::Theme;

/// A file that is removed when the test ends.
struct File(PathBuf);

impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn square(id: &str, name: &str, parent: &str, at: (i32, i32), size: i32) -> Value {
    let (x, y) = at;
    let ring = json!([
        [x, y],
        [x + size, y],
        [x + size, y + size],
        [x, y + size],
        [x, y]
    ]);
    json!({
        "type": "Feature", "id": id,
        "properties": {"name": name, "parent": parent, "people": x * 10 + y},
        "geometry": {"type": "Polygon", "coordinates": [ring]},
    })
}

/// Two regions, and the two districts of the first one.
fn country() -> File {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let path = env::temp_dir().join(format!("rex-map-{}-{count}.geojson", process::id()));
    let features = [
        square("W", "West", "country", (0, 0), 10),
        square("E", "East", "country", (10, 0), 10),
        square("W1", "Lakes", "W", (0, 0), 5),
        square("W2", "Hills", "W", (5, 5), 5),
    ];
    let file = json!({"type": "FeatureCollection", "features": features});
    fs::write(&path, file.to_string()).unwrap();
    File(path)
}

fn open() -> (Rex, Pane, File) {
    let (rex, file) = (Rex::start(crate::plugin()), country());
    let pane = rex.open("demo.rust.map", json!({"path": file.0, "title": "Land"}));
    pane.wait(|p| p.text().contains("West") && p.text().contains("East"));
    (rex, pane, file)
}

fn data(pane: &Pane) -> Value {
    pane.call("data", json!({})).unwrap()
}

fn names(pane: &Pane) -> Vec<String> {
    let areas = data(pane)["areas"].as_array().unwrap().clone();
    let names = areas.iter().map(|a| a["name"].as_str().unwrap().to_owned());
    names.collect()
}

fn footer(pane: &Pane) -> String {
    pane.text().lines().last().unwrap_or_default().to_owned()
}

fn shows(pane: &Pane, color: [u8; 3]) -> bool {
    let picture = pane.picture();
    picture.is_some_and(|p| p.rgb.chunks(3).any(|c| c == color))
}

#[test]
fn a_script_colors_the_areas() {
    let (rex, pane, _file) = open();
    // The numbers in the file are shown first.
    pane.wait_for("Land: people");
    let colors = Theme::Dark.amounts(5);
    let set = |name: &str, values: Value| {
        let args = json!({"name": name, "scale": "cases", "values": values});
        pane.call("set", args).unwrap()
    };
    let result = set("January", json!({"W": 1, "East": 2, "North": 3}));
    assert_eq!(result["matched"], 2);
    assert_eq!(result["unknown"], json!(["North"]));
    pane.wait_for("Land: January");
    set("February", json!({"W": 100, "E": null}));
    // The colors are the same for both months.
    assert_eq!(
        data(&pane)["limits"].as_array().unwrap().last(),
        Some(&json!(100.0))
    );
    pane.wait(|p| shows(p, colors[4]) && !shows(p, colors[0]));
    pane.key("V");
    pane.wait_for("Land: January");
    pane.wait(|p| shows(p, colors[0]) && !shows(p, colors[4]));
    // Everything survives a restart.
    rex.restart();
    pane.wait_for("Land: January");
    pane.wait(|p| shows(p, colors[0]));
    pane.call("remove", json!({})).unwrap();
    pane.wait_for("Land: people");
}

#[test]
fn the_keyboard_walks_through_the_areas() {
    let (_rex, pane, _file) = open();
    pane.key("tab");
    pane.wait(|p| footer(p).contains("East   100"));
    pane.key("shift+tab");
    pane.wait(|p| footer(p).contains("West   0"));
    pane.key("enter");
    pane.wait_for("Land / West");
    assert_eq!(names(&pane), ["Lakes", "Hills"]);
    pane.key("tab");
    pane.key("enter");
    pane.wait(|p| footer(p).contains("Hills   55"));
    pane.key("escape");
    pane.key("escape");
    pane.wait(|_| names(&pane) == ["West", "East"]);
    assert_eq!(data(&pane)["selected"], "West");
}

#[test]
fn the_list_finds_an_area_inside_another() {
    let (_rex, pane, _file) = open();
    pane.key("/");
    pane.wait_for("Search:");
    assert!(pane.text().contains("Lakes   0"));
    pane.key("h");
    pane.key("i");
    pane.wait(|p| !p.text().contains("Lakes"));
    pane.wait(|p| p.picture().is_none());
    pane.key("enter");
    pane.wait_for("Land / West");
    assert_eq!(data(&pane)["selected"], "Hills");
    pane.call("select", json!({"name": "E"})).unwrap();
    pane.wait(|p| footer(p).contains("East"));
    assert!(pane.call("select", json!({"name": "None"})).is_err());
}

#[test]
fn the_mouse_points_clicks_and_drags() {
    let (_rex, pane, _file) = open();
    let column = |p: &Pane, name: &str| {
        let text = p.text();
        let (row, line) = text
            .lines()
            .enumerate()
            .find(|(i, l)| *i > 1 && l.contains(name))?;
        let at = line.split(name).next()?.chars().count();
        Some((at as u16 + 1, row as u16))
    };
    let (x, y) = column(&pane, "East").unwrap();
    pane.point(x, y);
    pane.wait(|p| footer(p).contains("East   100"));
    pane.scroll(-3, x, y);
    pane.wait(|p| column(p, "West") != column(&pane, "East"));
    pane.key("0");
    let (x, y) = column(&pane, "West").unwrap();
    pane.click(x, y);
    pane.wait(|p| footer(p).contains("West   0"));
    pane.click(x, y);
    pane.wait_for("Land / West");
}

#[test]
fn says_what_is_wrong_with_a_file() {
    let rex = Rex::start(crate::plugin());
    let pane = rex.open("demo.rust.map", json!({}));
    pane.wait_for("Open a GeoJSON file");
    pane.key("tab");
    pane.key("enter");
    pane.call("open", json!({"path": "/no/such/file.geojson"}))
        .unwrap();
    pane.wait_for("/no/such/file.geojson: No such file");
    let file = country();
    pane.call("open", json!({"path": file.0})).unwrap();
    pane.wait_for("West");
}
