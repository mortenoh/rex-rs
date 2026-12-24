//! Uses the block the way a person does, with real containers. They exist only for the
//! test. Without Docker, these tests do nothing.

use std::process::{self, Command};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};

use crate::plugin;

const IMAGE: &str = "busybox:latest";

fn docker(args: &[&str]) -> Option<String> {
    let output = Command::new("docker").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    output.status.success().then_some(text)
}

/// A container with a name that no other one has. It is removed at the end.
struct Temp(String);

impl Temp {
    fn new(name: &str, script: &str) -> Option<Self> {
        // Windows containers cannot run this image.
        docker(&["info", "--format={{.OSType}}"]).filter(|os| os == "linux")?;
        let name = format!("rex-docker-test-{name}-{}", process::id());
        let temp = Self(name);
        let run = ["run", "--detach", "--init", "--name", &temp.0];
        docker(&[&run[..], &[IMAGE, "sh", "-c", script]].concat())?;
        Some(temp)
    }

    fn state(&self) -> Option<String> {
        docker(&["inspect", "--format={{.State.Status}}", &self.0])
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        docker(&["rm", "--force", "--volumes", &self.0]);
    }
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

/// The container in what the block reports.
fn find(pane: &Pane, temp: &Temp) -> Option<Value> {
    let status = status(pane);
    let all = status["containers"].as_array().unwrap();
    all.iter().find(|c| c["name"] == temp.0).cloned()
}

/// Opens the block with only this container in the list, so that no key can ever
/// reach another one.
fn open(rex: &Rex, temp: &Temp) -> Pane {
    let pane = rex.open("demo.rust.docker", json!({}));
    pane.resize(170, 44);
    pane.wait(|p| find(p, temp).is_some());
    pane.key("/");
    pane.paste(&temp.0);
    pane.key("enter");
    pane.wait_for("1 of 1");
    pane.wait_for(&temp.0);
    pane
}

#[test]
fn a_person_looks_after_a_container() {
    let script = "echo hello from inside; echo and an error >&2; exec sleep 1000";
    let Some(temp) = Temp::new("person", script) else {
        eprintln!("skipped, because there is no Docker");
        return;
    };
    let rex = Rex::start(plugin());
    let pane = open(&rex, &temp);
    pane.wait_for("hello from inside");
    pane.wait_for("and an error");
    // It is measured without being asked.
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["memory"].is_string()));
    pane.key(".");
    pane.wait_for("Processor");
    pane.key(".");
    pane.wait_for("Image: busybox:latest");
    pane.key(".");
    pane.wait_for("sleep 1000");
    pane.key(".");
    pane.wait_for("hello from inside");

    pane.key("s");
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["state"] == "exited"));
    assert_eq!(temp.state().as_deref(), Some("exited"));
    pane.key("s");
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["state"] == "running"));
    pane.wait(|p| status(p)["running"].is_null());
    pane.key("u");
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["state"] == "paused"));
    pane.wait(|p| status(p)["running"].is_null());
    pane.key("u");
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["state"] == "running"));
    pane.wait(|p| status(p)["running"].is_null());

    // Nothing is removed without a question that names it.
    pane.key("d");
    pane.wait_for(&format!("Remove {}", temp.0));
    pane.key("c");
    pane.wait_for("It is running. Remove the container");
    pane.key("escape");
    assert_eq!(temp.state().as_deref(), Some("running"));
    pane.key("d");
    pane.key("c");
    pane.wait_for("It is running. Remove the container");
    pane.key("enter");
    pane.wait(|p| find(p, &temp).is_none());
    assert_eq!(temp.state(), None);
}

#[test]
fn a_failure_is_visible_and_explained() {
    let Some(temp) = Temp::new("failure", "echo no such plant >&2; exit 3") else {
        eprintln!("skipped, because there is no Docker");
        return;
    };
    let rex = Rex::start(plugin());
    let pane = open(&rex, &temp);
    pane.wait(|p| find(p, &temp).is_some_and(|c| c["state"] == "exited"));
    pane.wait_for("Exited (3)");
    pane.wait_for("no such plant");
    pane.key("e");
    pane.wait_for("is not running");
    pane.key("a");
    pane.wait_for("Press a to show the stopped ones");
    pane.key("a");
    pane.wait_for("Exited (3)");
    // Something else removes it meanwhile, and the block notices.
    docker(&["rm", &temp.0]);
    pane.wait(|p| find(p, &temp).is_none());
}

#[test]
fn it_opens_with_or_without_docker() {
    let rex = Rex::start(plugin());
    let pane = rex.open("demo.rust.docker", json!({}));
    pane.wait(|p| {
        let s = status(p);
        s["error"].is_string() || s["context"] != ""
    });
    for (columns, rows) in [(30, 8), (60, 20), (200, 60), (3, 2), (100, 30)] {
        pane.resize(columns, rows);
        // Only keys that show something.
        for key in [
            "1", "2", "2", "3", "4", "5", "?", "escape", "@", "enter", "tab",
        ] {
            pane.key(key);
        }
    }
    // A menu with nothing but questions, and all of them are declined.
    if status(&pane)["error"].is_null() {
        pane.wait(|p| status(p)["context"] != "");
        for key in ["c", "i", "a", "b", "n", "v"] {
            pane.key("D");
            pane.wait_for("Clean up");
            pane.key(key);
            pane.wait_for("esc: no");
            pane.key("escape");
        }
        assert!(status(&pane)["running"].is_null());
    }
}
