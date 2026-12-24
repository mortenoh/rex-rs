//! Uses the block the way a person does. Tests that need a GPU are skipped without one.

use std::path::PathBuf;
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};
use rex_gpu::Gpu;

use crate::plugin;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("rex-shader-{name}-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn no_gpu() -> bool {
    let missing = Gpu::open().is_err();
    if missing {
        eprintln!("skipped: no GPU");
    }
    missing
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

/// Waits until the first pixel has this color.
fn shows(pane: &Pane, color: [u8; 3]) {
    pane.wait(|p| p.picture().is_some_and(|p| p.rgb[..3] == color));
}

const RED: &str = "fn color(at: vec2f) -> vec3f { return vec3f(1.0, 0.0, 0.0); }";
const GREEN: &str = "void mainImage(out vec4 c, in vec2 at) { c = vec4(0.0, 1.0, 0.0, 1.0); }";

#[test]
fn the_examples_are_correct() {
    for path in ["planet.wgsl", "tunnel.glsl", "waves.wgsl"] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("shaders")
            .join(path);
        let source = fs::read_to_string(&path).unwrap();
        let language = rex_gpu::Language::of(&path).unwrap();
        rex_gpu::check(&source, language).unwrap();
    }
}

#[test]
fn a_saved_file_is_shown_at_once() {
    if no_gpu() {
        return;
    }
    let (rex, dir) = (Rex::start(plugin()), Temp::new("live"));
    dir.write("a.wgsl", RED);
    dir.write("b.glsl", GREEN);
    let pane = rex.open("demo.rust.shader", json!({"path": dir.0}));
    shows(&pane, [255, 0, 0]);
    dir.write("a.wgsl", &RED.replace("0.0);", "1.0);"));
    shows(&pane, [255, 0, 255]);

    // A mistake is shown with its line, and the old picture stays.
    dir.write(
        "a.wgsl",
        "\n\nfn color(at: vec2f) -> vec3f { return wrong; }",
    );
    pane.wait_for("Line 3");
    assert_eq!(status(&pane)["problem"]["line"], 3);
    shows(&pane, [255, 0, 255]);
    dir.write("a.wgsl", RED);
    shows(&pane, [255, 0, 0]);
    pane.wait(|p| !p.text().contains("Line 3"));

    pane.key("n");
    shows(&pane, [0, 255, 0]);
    pane.key("/");
    pane.wait_for("Search");
    pane.key("a");
    pane.key(".");
    pane.key("enter");
    shows(&pane, [255, 0, 0]);
    rex.restart();
    pane.wait_for("a.wgsl");
}

#[test]
fn time_and_the_pointer_reach_the_shader() {
    if no_gpu() {
        return;
    }
    let (rex, dir) = (Rex::start(plugin()), Temp::new("scene"));
    let pane = rex.open("demo.rust.shader", json!({}));
    pane.wait(|p| p.picture().is_some());
    let source = "fn color(at: vec2f) -> vec3f { \
        return vec3f(scene.mouse / scene.size, step(0.2, scene.time)); }";
    pane.call("set", json!({"source": source})).unwrap();
    pane.point(40, 6);
    pane.wait(|p| {
        let rgb = p.picture().unwrap().rgb;
        rgb[0].abs_diff(129) < 3 && rgb[1].abs_diff(72) < 3 && rgb[2] == 255
    });
    pane.key("space");
    pane.wait_for("paused");
    let before = status(&pane)["time"].clone();
    pane.point(79, 6);
    pane.wait(|p| p.picture().unwrap().rgb[0] > 250);
    assert_eq!(status(&pane)["time"], before);

    let error = pane
        .call("set", json!({"source": "fn color() { oops }"}))
        .unwrap_err();
    assert!(error.contains("Line 1"), "{error}");
    let path = dir.0.join("shot.png");
    pane.call("shot", json!({"path": path})).unwrap();
    assert_eq!(fs::read(path).unwrap()[1..4], *b"PNG");
}
