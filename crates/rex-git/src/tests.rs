//! Uses the block the way a person does, in repositories that exist only for the test.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};

use crate::plugin;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Temp {
    /// A repository with two commits, whose settings do not depend on those of the user.
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("rex-git-{}-{count}", process::id()));
        fs::create_dir_all(dir.join("here")).unwrap();
        let temp = Self(dir.canonicalize().unwrap());
        temp.git("init -q -b main .");
        temp.settings();
        temp.write(
            "notes.txt",
            "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n",
        );
        temp.write("other.txt", "other\n");
        temp.commit("First commit");
        temp.write("other.txt", "other\nmore\n");
        temp.commit("Second commit");
        temp
    }

    fn settings(&self) {
        for (name, value) in [
            ("user.name", "Ada Example"),
            ("user.email", "ada@example.com"),
            ("commit.gpgSign", "false"),
            ("tag.gpgSign", "false"),
            ("core.hooksPath", "/dev/null"),
            ("core.autocrlf", "false"),
            ("push.default", "simple"),
            ("rebase.updateRefs", "false"),
        ] {
            self.git(&format!("config {name} {}", value.replace(' ', "\u{a0}")));
        }
    }

    fn path(&self) -> PathBuf {
        self.0.join("here")
    }

    /// Runs Git. A no-break space stands for a space within an argument.
    fn git(&self, args: &str) -> String {
        self.git_in(&self.path(), args)
    }

    fn git_in(&self, dir: &Path, args: &str) -> String {
        let args = args.split(' ').map(|a| a.replace('\u{a0}', " "));
        let mut command = Command::new("git");
        let output = command.args(args).current_dir(dir).output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{error}");
        String::from_utf8_lossy(&output.stdout).trim_end().into()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }

    fn commit(&self, message: &str) {
        self.git("add --all");
        self.git(&format!("commit -q -m {}", message.replace(' ', "\u{a0}")));
    }

    fn subjects(&self) -> Vec<String> {
        let text = self.git("log --format=%s");
        text.lines().map(String::from).collect()
    }

    /// A second repository that serves as the remote, called `origin`.
    fn remote(&self) {
        let there = self.0.join("there.git");
        self.git_in(&self.0, "init -q --bare -b main there.git");
        self.git(&format!("remote add origin {}", there.display()));
        self.git("push -q -u origin main");
    }
}

fn open(rex: &Rex, temp: &Temp) -> Pane {
    let pane = rex.open("demo.rust.git", json!({"path": temp.path()}));
    pane.resize(120, 40);
    pane.wait_for("Second commit");
    pane.wait_for("here on main");
    pane
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

/// Waits until no command is running and everything was read again.
fn settled(pane: &Pane, is: impl Fn(&Value) -> bool) {
    pane.wait(|p| {
        let s = status(p);
        s["running"].is_null() && is(&s)
    });
}

fn keys(pane: &Pane, names: &str) {
    for name in names.split(' ') {
        pane.key(name);
    }
}

fn typed(pane: &Pane, text: &str) {
    pane.paste(text);
    pane.key("enter");
}

fn staged(s: &Value) -> Vec<(String, bool, bool)> {
    let files = s["files"].as_array().unwrap();
    let is = |f: &Value, name: &str| f[name].as_bool().unwrap();
    let file = |f: &Value| {
        let path = f["path"].as_str().unwrap().to_owned();
        (path, is(f, "staged"), is(f, "unstaged"))
    };
    files.iter().map(file).collect()
}

#[test]
fn a_person_stages_and_commits() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    let pane = open(&rex, &temp);
    pane.wait_for("No file has changed.");
    temp.write(
        "notes.txt",
        "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n",
    );
    temp.write("a new file.txt", "new\n");
    pane.call("refresh", json!({})).unwrap();
    pane.wait_for("a new file.txt");
    pane.wait_for("+new");
    pane.key("arrow_down");
    pane.wait_for("+ONE");

    pane.key("space");
    settled(&pane, |s| {
        staged(s).contains(&("notes.txt".into(), true, false))
    });
    pane.wait_for("Staged changes");
    pane.key("c");
    pane.wait_for("Commit message");
    // Escape keeps the text for the next time.
    pane.paste("Change the notes\n\nWith a reason.");
    pane.key("escape");
    pane.key("c");
    pane.wait_for("With a reason.");
    pane.key("enter");
    pane.wait_for("Change the notes");
    settled(&pane, |s| s["subject"] == "Change the notes");
    assert_eq!(temp.git("log -1 --format=%b"), "With a reason.");
    // The other file was not staged, so it is still there.
    assert_eq!(
        staged(&status(&pane)),
        [("a new file.txt".into(), false, true)]
    );

    // Without a staged file, it offers to take all of them.
    pane.key("c");
    pane.wait_for("Nothing is staged");
    pane.key("enter");
    typed(&pane, "Add a file");
    settled(&pane, |s| {
        s["subject"] == "Add a file" && staged(s).is_empty()
    });
}

#[test]
fn a_part_of_a_file_is_staged() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write(
        "notes.txt",
        "ONE\nTWO\nthree\nfour\nfive\nsix\nseven\nEIGHT\n",
    );
    let pane = open(&rex, &temp);
    pane.wait_for("+EIGHT");
    // The second change only.
    keys(&pane, "enter arrow_down space");
    settled(&pane, |s| staged(s) == [("notes.txt".into(), true, true)]);
    let index = temp.git("show :notes.txt");
    assert!(
        index.starts_with("one\ntwo\n") && index.ends_with("EIGHT"),
        "{index}"
    );

    // A single line of the first change.
    pane.wait(|p| !p.text().contains("+EIGHT"));
    keys(&pane, "a arrow_down arrow_down space");
    pane.wait(|_| temp.git("show :notes.txt").contains("ONE"));
    assert_eq!(temp.git("show :notes.txt").lines().next(), Some("one"));

    // Takes the second change back again, on the other tab.
    settled(&pane, |_| true);
    pane.key("escape");
    pane.key(".");
    pane.wait_for("+EIGHT");
    keys(&pane, "enter arrow_down arrow_down space");
    pane.wait(|_| !temp.git("show :notes.txt").contains("EIGHT"));
    // None of this has changed the file itself.
    assert!(temp.read("notes.txt").starts_with("ONE\nTWO"));
}

#[test]
fn nothing_is_thrown_away_without_a_question() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write("notes.txt", "changed\n");
    temp.write("extra.txt", "extra\n");
    let pane = open(&rex, &temp);
    pane.wait_for("extra.txt");
    pane.key("d");
    pane.wait_for("Delete extra.txt?");
    pane.key("escape");
    pane.key("d");
    pane.wait_for("Git has no copy of it");
    assert_eq!(temp.read("extra.txt"), "extra\n");
    pane.key("enter");
    settled(&pane, |s| staged(s).len() == 1);
    assert!(!temp.path().join("extra.txt").exists());
    assert_eq!(temp.read("notes.txt"), "changed\n");
    pane.key("d");
    pane.wait_for("Bring notes.txt back");
    pane.key("enter");
    settled(&pane, |s| staged(s).is_empty());
    assert!(temp.read("notes.txt").starts_with("one\n"));
}

#[test]
fn branches_are_made_merged_and_deleted() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    let pane = open(&rex, &temp);
    keys(&pane, "3 n");
    typed(&pane, "feature");
    settled(&pane, |s| s["branch"] == "feature");
    temp.write("feature.txt", "feature\n");
    temp.commit("Add the feature");
    pane.call("refresh", json!({})).unwrap();
    settled(&pane, |s| s["subject"] == "Add the feature");
    pane.wait_for("* feature");

    keys(&pane, "arrow_down space");
    settled(&pane, |s| s["branch"] == "main");
    pane.wait_for("* main");
    // Its commits are nowhere else, so Git refuses at first.
    keys(&pane, "arrow_down d enter");
    pane.wait_for("were not merged");
    pane.key("escape");
    pane.key("M");
    pane.wait_for("Merge feature into main?");
    pane.key("enter");
    settled(&pane, |s| s["subject"] == "Add the feature");
    keys(&pane, "d enter");
    pane.wait(|_| temp.git("branch --format=%(refname:short)") == "main");
}

#[test]
fn commits_are_changed() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    for name in ["a", "b", "c"] {
        temp.write(name, name);
        temp.commit(&format!("Add {name}"));
    }
    let pane = open(&rex, &temp);
    let all = ["Add c", "Add b", "Add a", "Second commit", "First commit"];
    assert_eq!(temp.subjects(), all);
    let wait = |subjects: &[&str]| {
        pane.wait(|p| status(p)["running"].is_null() && temp.subjects() == subjects);
        assert_eq!(status(&pane)["waiting"], Value::Null);
        // The block has to know the new commits before the next key.
        let first = temp.git("log -1 --format=%h");
        pane.wait_for(&first);
        settled(&pane, |s| s["commit"] == temp.git("rev-parse HEAD"));
    };
    // Moves the newest one down and up again.
    keys(&pane, "4 ctrl+j");
    pane.wait_for("down by one?");
    pane.key("enter");
    wait(&["Add b", "Add c", "Add a", "Second commit", "First commit"]);
    keys(&pane, "arrow_down ctrl+k enter");
    wait(&all);
    // Gives an older commit another message.
    keys(&pane, "home arrow_down r");
    pane.wait_for("New message");
    typed(&pane, " and it's \"$quoted\"");
    wait(&[
        "Add c",
        "Add b and it's \"$quoted\"",
        "Add a",
        "Second commit",
        "First commit",
    ]);
    // Joins it with the one before, and drops the newest.
    keys(&pane, "home arrow_down f enter");
    wait(&["Add c", "Add a", "Second commit", "First commit"]);
    assert_eq!(temp.git("show --format= --name-only HEAD^"), "a\nb");
    keys(&pane, "home d");
    pane.wait_for("Remove \"Add c\"");
    pane.key("enter");
    wait(&["Add a", "Second commit", "First commit"]);
    // The very first commit is a special case.
    keys(&pane, "end r");
    pane.wait_for("New message");
    typed(&pane, " of all");
    wait(&["Add a", "Second commit", "First commit of all"]);
}

#[test]
fn staged_changes_go_into_an_older_commit() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write("later.txt", "later\n");
    temp.commit("Third commit");
    temp.write("other.txt", "other\nmore\nforgotten\n");
    let pane = open(&rex, &temp);
    pane.wait_for("+forgotten");
    pane.key("space");
    settled(&pane, |s| staged(s) == [("other.txt".into(), true, false)]);
    keys(&pane, "4 arrow_down A");
    pane.wait_for("staged changes to \"Second commit\"");
    pane.key("enter");
    settled(&pane, |s| staged(s).is_empty());
    assert_eq!(
        temp.subjects(),
        ["Third commit", "Second commit", "First commit"]
    );
    assert!(temp.git("show HEAD^:other.txt").ends_with("forgotten"));
}

#[test]
fn commits_are_copied_from_another_branch() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.git("switch -q -c side");
    for name in ["a", "b"] {
        temp.write(name, name);
        temp.commit(&format!("Add {name}"));
    }
    temp.git("switch -q main");
    let pane = open(&rex, &temp);
    keys(&pane, "3 arrow_down");
    pane.wait_for("Commits of side");
    pane.key("enter");
    pane.wait_for("Add b");
    settled(&pane, |_| pane.text().contains("1 of 4"));
    // What is shown is not the current branch, so it cannot be changed.
    pane.key("d");
    pane.wait_for("Check side out");
    keys(&pane, "c c v");
    pane.wait_for("Copy 2 commits");
    pane.key("enter");
    pane.wait(|_| {
        temp.subjects()
            .starts_with(&["Add b".into(), "Add a".into()])
    });
}

#[test]
fn marked_commits_are_copied_in_their_order() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.git("switch -q -c side");
    for text in ["1", "2", "3"] {
        // Each one needs the one before.
        temp.write("count", text);
        temp.commit(&format!("Count {text}"));
    }
    temp.git("switch -q main");
    let pane = open(&rex, &temp);
    keys(&pane, "3 arrow_down enter");
    pane.wait_for("Count 3");
    settled(&pane, |_| pane.text().contains("1 of 5"));
    keys(&pane, "c c c escape");
    // The list shows the current branch again, without the marked commits.
    settled(&pane, |_| pane.text().contains("1 of 2"));
    keys(&pane, "4 v");
    pane.wait_for("Copy 3 commits");
    pane.key("enter");
    pane.wait(|_| temp.subjects().first().is_some_and(|s| s == "Count 3"));
    assert_eq!(temp.read("count"), "3");
}

#[test]
fn a_conflict_is_settled() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.git("switch -q -c side");
    temp.write("other.txt", "side\n");
    temp.commit("Change on the side");
    temp.git("switch -q main");
    temp.write("other.txt", "main\n");
    temp.commit("Change on main");
    let pane = open(&rex, &temp);
    keys(&pane, "3 arrow_down M enter");
    pane.wait_for("Merging failed");
    pane.wait_for("Press m to go on");
    pane.key("enter");
    settled(&pane, |s| {
        s["waiting"] == "merge" && s["files"][0]["conflict"] == true
    });
    pane.wait_for("merge waits");
    keys(&pane, "2 space");
    pane.wait_for("Conflict in other.txt");
    pane.key("t");
    settled(&pane, |s| s["files"][0]["conflict"] == false);
    assert_eq!(temp.read("other.txt"), "side\n");
    keys(&pane, "m c");
    settled(&pane, |s| s["waiting"].is_null());
    assert!(temp.subjects()[0].starts_with("Merge branch 'side'"));
}

#[test]
fn commits_go_to_a_remote_and_come_back() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.remote();
    temp.write("mine.txt", "mine\n");
    temp.commit("Mine");
    let pane = open(&rex, &temp);
    pane.wait_for("↑1");
    pane.key("P");
    settled(&pane, |s| s["ahead"] == 0 && s["upstream"] == "origin/main");
    assert_eq!(
        temp.git("rev-parse origin/main"),
        temp.git("rev-parse main")
    );

    // Somebody else pushes.
    let there = temp.0.join("there.git");
    temp.git_in(&temp.0, &format!("clone -q {} else", there.display()));
    let other = temp.0.join("else");
    for config in [
        "user.name Eve",
        "user.email eve@example.com",
        "commit.gpgSign false",
    ] {
        temp.git_in(&other, &format!("config {config}"));
    }
    temp.git_in(&other, "commit -q --allow-empty -m Theirs");
    temp.git_in(&other, "push -q");
    pane.key("F");
    settled(&pane, |s| s["behind"] == 1);
    pane.key("p");
    settled(&pane, |s| s["behind"] == 0 && s["subject"] == "Theirs");

    // A new branch gets its upstream with the first push.
    temp.git("switch -q -c topic");
    pane.call("refresh", json!({})).unwrap();
    settled(&pane, |s| s["branch"] == "topic");
    pane.key("P");
    settled(&pane, |s| s["upstream"] == "origin/topic");
}

#[test]
fn changes_are_stashed() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write("other.txt", "changed\n");
    let pane = open(&rex, &temp);
    pane.wait_for("+changed");
    keys(&pane, "s a");
    pane.wait_for("Name of the stash");
    typed(&pane, "for later");
    settled(&pane, |s| s["stashes"] == 1 && staged(s).is_empty());
    pane.wait_for("for later");
    pane.key("5");
    pane.wait_for("+changed");
    pane.key("d");
    pane.wait_for("Delete the stash");
    pane.key("escape");
    pane.key("g");
    settled(&pane, |s| s["stashes"] == 0 && staged(s).len() == 1);
    assert_eq!(temp.read("other.txt"), "changed\n");
}

#[test]
fn new_and_staged_files_are_stashed() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write("new.txt", "new\n");
    let pane = open(&rex, &temp);
    pane.wait_for("new.txt");
    keys(&pane, "s u");
    pane.wait_for("Name of the stash");
    typed(&pane, "with new");
    settled(&pane, |s| s["stashes"] == 1 && staged(s).is_empty());
    assert!(!temp.path().join("new.txt").exists());
    keys(&pane, "5 g");
    settled(&pane, |s| s["stashes"] == 0 && staged(s).len() == 1);
    assert_eq!(temp.read("new.txt"), "new\n");

    // What is staged stays, and the rest comes back later.
    temp.write("other.txt", "staged\n");
    temp.git("add other.txt");
    temp.write("notes.txt", "not staged\n");
    pane.call("refresh", json!({})).unwrap();
    settled(&pane, |s| staged(s).len() == 3);
    keys(&pane, "2 s k");
    pane.wait_for("Name of the stash");
    typed(&pane, "keep");
    settled(&pane, |s| s["stashes"] == 1 && staged(s).len() == 2);
    assert_eq!(temp.read("other.txt"), "staged\n");
    assert!(temp.read("notes.txt").starts_with("one\n"));
}

#[test]
fn only_the_chosen_file_is_deleted() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    // To Git, the first name is also a pattern for the second one.
    temp.write("[id].txt", "first\n");
    temp.write("i.txt", "second\n");
    let pane = open(&rex, &temp);
    pane.wait_for("[id].txt");
    pane.key("/");
    typed(&pane, "[id]");
    pane.wait_for("1 of 1");
    pane.key("d");
    pane.wait_for("Delete [id].txt?");
    pane.key("enter");
    settled(&pane, |s| staged(s).len() == 1);
    assert_eq!(temp.read("i.txt"), "second\n");
}

#[test]
fn the_original_of_a_copy_is_left_alone() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.git("config status.renames copies");
    let notes = temp.read("notes.txt");
    temp.write("copy.txt", &notes);
    temp.write("notes.txt", &format!("{notes}more\n"));
    temp.git("add .");
    let pane = open(&rex, &temp);
    pane.wait_for("copy.txt");
    pane.key("/");
    typed(&pane, "copy");
    pane.wait_for("1 of 1");
    pane.key("d");
    pane.wait_for("Delete copy.txt?");
    pane.key("enter");
    settled(&pane, |s| staged(s) == [("notes.txt".into(), true, false)]);
    assert!(!temp.path().join("copy.txt").exists());
    assert!(temp.read("notes.txt").ends_with("more\n"));
}

#[test]
fn a_slow_command_can_be_stopped() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    // A hook that hangs, like a password manager that waits for its owner.
    let hooks = temp.0.join("hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(&hook, "#!/bin/sh\nexec sleep 30\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(&hook, mode).unwrap();
    temp.git(&format!("config core.hooksPath {}", hooks.display()));
    temp.write("other.txt", "changed\n");
    let pane = open(&rex, &temp);
    pane.wait_for("+changed");
    pane.key("space");
    settled(&pane, |s| staged(s) == [("other.txt".into(), true, false)]);
    pane.key("c");
    typed(&pane, "A message to keep");
    pane.wait_for("Committing ...");
    // Everything else goes on meanwhile, but only one command runs at a time.
    keys(&pane, "4 arrow_down");
    pane.wait_for("First commit");
    pane.key("F");
    pane.wait(|p| status(p)["running"] == "Committing");
    pane.key("escape");
    settled(&pane, |s| s["subject"] == "Second commit");
    let lock = temp.path().join(".git/index.lock");
    pane.wait(|_| !lock.exists());
    keys(&pane, "2 c");
    pane.wait_for("A message to keep");
}

#[test]
fn the_mouse_works() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    temp.write(
        "notes.txt",
        "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\nEIGHT\n",
    );
    let pane = open(&rex, &temp);
    pane.wait_for("+EIGHT");
    let find = |text: &str| {
        let screen = pane.text();
        let (row, line) = screen
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(text))
            .unwrap();
        let column = line[..line.find(text).unwrap()].chars().count();
        (column as u16, row as u16)
    };
    let click = |text: &str| {
        let (x, y) = find(text);
        pane.click(x, y);
    };
    click("First commit");
    pane.wait_for("2 of 2");
    pane.wait_for("Ada Example");
    click("notes.txt");
    // A click on a change selects it, and then Space stages it.
    click("M notes.txt");
    pane.wait_for("+EIGHT");
    click("+EIGHT");
    pane.key("space");
    settled(&pane, |s| staged(s) == [("notes.txt".into(), true, true)]);
    assert!(temp.git("show :notes.txt").ends_with("EIGHT"));
    assert!(temp.git("show :notes.txt").starts_with("one"));
}

#[test]
fn folders_without_a_repository_are_no_problem() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    let pane = rex.open("demo.rust.git", json!({"path": temp.0}));
    pane.wait_for("Cannot read");
    pane.wait_for("not a git repository");
    for key in [
        "space", "c", "P", "enter", "1", "4", "d", "?", "escape", "R",
    ] {
        pane.key(key);
    }
    pane.call("open", json!({"path": temp.path()})).unwrap();
    pane.wait_for("here on main");

    // One without any commit works, too.
    fs::create_dir(temp.0.join("empty")).unwrap();
    temp.git_in(&temp.0, "init -q -b main empty");
    fs::write(temp.0.join("empty/first.txt"), "first\n").unwrap();
    pane.call("open", json!({"path": temp.0.join("empty")}))
        .unwrap();
    pane.wait_for("first.txt");
    pane.wait_for("+first");
    pane.key("space");
    settled(&pane, |s| staged(s) == [("first.txt".into(), true, false)]);
    pane.key("space");
    settled(&pane, |s| staged(s) == [("first.txt".into(), false, true)]);
    // The last repositories are remembered.
    keys(&pane, "1 enter");
    pane.wait_for("Repositories");
    pane.wait_for("here");
}

#[test]
fn the_help_runs_commands() {
    let (rex, temp) = (Rex::start(plugin()), Temp::new());
    let pane = open(&rex, &temp);
    pane.key("?");
    pane.wait_for("amend the last commit");
    pane.key("i");
    pane.wait_for("Moving around");
    pane.key("enter");
    pane.key("?");
    pane.key("@");
    pane.wait_for("Nothing yet");
    pane.key("escape");
    // It fits into small panes, too.
    for (columns, rows) in [(30, 8), (60, 20), (200, 60), (3, 2)] {
        pane.resize(columns, rows);
        keys(&pane, "1 2 3 4 5 ? escape");
    }
    assert_eq!(temp.subjects(), ["Second commit", "First commit"]);
}
