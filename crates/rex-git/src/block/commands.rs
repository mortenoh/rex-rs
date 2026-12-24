//! What the keys do in each panel.

use rex_block::process::{copy, split};
use rex_widgets::panels::Item;

use super::{Act, GitBlock};
use crate::git::{File, Kind};
use crate::keys::{self, BRANCHES, COMMITS, FILES, STASH, STATUS};
use crate::work::{self, Rewrite, Run, short};

impl GitBlock {
    /// Opens the selected row.
    pub(super) fn enter(&mut self) {
        match self.ui.focus() {
            STATUS => self.repositories(),
            FILES => {
                let Some(file) = self.file().cloned() else {
                    return;
                };
                if file.conflict {
                    self.settle(&file);
                    return;
                }
                self.ui.enter_view();
                self.choose(None);
            }
            BRANCHES => {
                let of = self.this_ref().filter(|r| !r.current);
                self.of = of.map(|r| r.name.clone());
                self.ui.panels[COMMITS].set_tab(0);
                self.ui.panels[COMMITS].rows_mut().select(0);
                self.ui.set_focus(COMMITS);
                self.due = true;
                self.look();
            }
            _ => self.ui.enter_view(),
        }
        self.hint();
    }

    pub(super) fn back(&mut self) {
        if self.pick.take().is_some() {
            self.mark();
        } else if self.ui.focus() == COMMITS && self.of.take().is_some() {
            self.ui.set_focus(BRANCHES);
            self.due = true;
            self.look();
        }
        self.hint();
    }

    pub(super) fn repositories(&mut self) {
        let recent = self.state.recent.iter().enumerate();
        let mut items: Vec<_> = recent
            .map(|(i, path)| {
                let key = if i < 9 {
                    (i + 1).to_string()
                } else {
                    String::new()
                };
                let name = path.rsplit('/').next().unwrap_or(path);
                Item::new(&key, format!("{name}   in {path}"), Act::Open(path.clone()))
            })
            .collect();
        items.push(Item::new("o", "Another folder ...", Act::Path));
        self.ui.menu("Repositories", items);
    }

    pub(super) fn settle(&mut self, file: &File) {
        let mark = Run::new("Staging", work::toggle(file).steps);
        let items = vec![
            Item::new(
                "space",
                "The conflict is settled in the file",
                Act::Run(mark),
            ),
            Item::new(
                "o",
                "Take the version of the current branch (\"ours\")",
                Act::Run(work::take(file, false)),
            ),
            Item::new(
                "t",
                "Take the version that is being applied (\"theirs\")",
                Act::Run(work::take(file, true)),
            ),
        ];
        self.ui.menu(format!("Conflict in {}", file.path), items);
    }

    pub(super) fn act(&mut self, act: Act, text: String) {
        let text = text.trim_end().to_owned();
        let blank = text.trim().is_empty();
        match act {
            Act::Run(run) => self.run(run),
            Act::Ask(ask) => self.ask(ask),
            Act::Key(name) => {
                self.command(name);
            }
            Act::Open(path) => self.open(&path),
            Act::Path => {
                self.ui
                    .type_in("Open a repository", "~/", false, Act::Open(String::new()))
            }
            Act::Pull(how) => self.run(work::pull(Some(how))),
            Act::StageAndCommit => self.write_message(true),
            Act::Stash(how) => self.ui.type_in(
                "Name of the stash (may be empty)",
                "",
                false,
                Act::StashName(how),
            ),
            Act::StashName(how) => self.run(work::stash(&text, how)),
            _ if blank => self.ui.complain("Nothing was typed, so nothing happened"),
            Act::Commit { stage } => self.run(work::commit(text, stage)),
            Act::Reword(hash) => {
                let mut commits = self.history.commits.iter();
                let Some(at) = commits.position(|c| c.hash == hash) else {
                    return self.ui.complain("The commit is no longer there");
                };
                match work::reword(&self.history.commits, at, text) {
                    Ok(run) => self.run(run),
                    Err(e) => self.ui.complain(e),
                }
            }
            Act::Branch(from) => self.run(work::new_branch(text.trim(), &from)),
            Act::Rename(old) => self.run(work::rename_branch(&old, text.trim())),
            Act::Tag(at) => self.run(work::tag(text.trim(), &at)),
        }
        self.hint();
    }

    pub(super) fn write_message(&mut self, stage: bool) {
        let draft = self.ui.draft.clone();
        let act = Act::Commit { stage };
        self.ui.type_in("Commit message", &draft, true, act);
    }

    /// Does what a key stands for. Returns whether it is one.
    pub(super) fn command(&mut self, name: &str) -> bool {
        match name {
            "?" => {
                let keys = [self.keys(), keys::COMMON];
                self.ui.help(&keys, Act::Key);
            }
            "i" => self.ui.tell_moves(),
            "o" => self.act(Act::Path, String::new()),
            "@" => {
                let mut lines: Vec<_> =
                    self.runner.log().iter().map(|l| l.clone().into()).collect();
                if lines.is_empty() {
                    lines.push("Nothing yet. Commands that only read are not listed.".into());
                }
                self.ui.tell("Git commands", lines);
            }
            "R" => {
                self.due = true;
                self.now.mark.clear();
                if self.repo.is_none() {
                    let path = self.state.path.clone();
                    self.open(&path);
                }
            }
            // In the help, Enter stands for opening the row.
            "enter" => self.enter(),
            _ if self.repo.is_none() => return false,
            "p" => self.pull(),
            "P" => self.push(),
            "F" => self.run(work::fetch()),
            "m" => self.go_on(),
            "escape" => self.back(),
            _ if self.ui.is_in_view() => return self.pick_key(name),
            _ => {
                return match self.ui.focus() {
                    FILES => self.file_command(name),
                    BRANCHES => self.branch_command(name),
                    COMMITS => self.commit_command(name),
                    STASH => self.stash_command(name),
                    _ => false,
                };
            }
        }
        true
    }

    pub(super) fn pull(&mut self) {
        let status = &self.now.status;
        if status.upstream.is_none() {
            self.ui.complain("This branch has no upstream to pull from");
        } else if status.ahead > 0 && status.behind > 0 {
            let items = vec![
                Item::new(
                    "r",
                    "Put your commits on top of the new ones",
                    Act::Pull("--rebase"),
                ),
                Item::new("m", "Merge", Act::Pull("--no-rebase")),
            ];
            self.ui.menu("Both sides have new commits", items);
        } else {
            self.run(work::pull(None));
        }
    }

    pub(super) fn push(&mut self) {
        let status = self.now.status.clone();
        let Some(branch) = status.branch else {
            return self.ui.complain("No branch is checked out");
        };
        let remotes = &self.history.remotes;
        let Some(remote) = remotes.iter().find(|r| *r == "origin").or(remotes.first()) else {
            return self.ui.complain("This repository has no remote");
        };
        if status.ahead > 0 && status.behind > 0 {
            self.ask(work::force_push(status.behind));
        } else {
            let run = work::push(&branch, status.upstream.is_some(), remote);
            self.run(run);
        }
    }

    /// Offers what is possible with an operation that waits.
    pub(super) fn go_on(&mut self) {
        let Some(operation) = self.now.operation else {
            return self.ui.complain("No merge or rebase is waiting");
        };
        let run = |how: &str| work::operate(operation, how);
        let abort = run("abort").ask(
            "Abort",
            format!("Give up the {operation} and go back to how it was before?"),
        );
        let mut items = vec![
            Item::new("c", "Continue", Act::Run(run("continue"))),
            Item::new("a", "Abort", Act::Ask(abort)),
        ];
        if operation != "merge" {
            items.push(Item::new("s", "Skip this commit", Act::Run(run("skip"))));
        }
        self.ui.menu(format!("The {operation} waits"), items);
    }

    pub(super) fn file_command(&mut self, name: &str) -> bool {
        let files = &self.now.status.files;
        let staged = files.iter().any(File::has_staged);
        let unstaged = files.iter().any(File::has_unstaged);
        match name {
            "a" if unstaged => self.run(work::stage_all()),
            "a" if staged => self.run(work::unstage_all()),
            "c" if self.now.operation == Some("merge") || staged => self.write_message(false),
            "c" if unstaged => self.ui.ask(
                "Commit",
                "Nothing is staged. Stage all files and commit them?",
                Act::StageAndCommit,
            ),
            "a" | "c" | "s" | "D" if files.is_empty() => self.ui.complain("No file has changed"),
            "A" if !staged => self.ui.complain("Nothing is staged"),
            "A" => match self.history.commits.first() {
                // The list may show another branch.
                Some(last) if self.of.is_none() => {
                    let ask = work::amend(last);
                    self.ask(ask);
                }
                _ => self.ui.complain("The last commit is not in the list"),
            },
            "s" => {
                let mut items = vec![
                    Item::new("a", "All changes", Act::Stash(None)),
                    Item::new(
                        "u",
                        "All changes and new files",
                        Act::Stash(Some("--include-untracked")),
                    ),
                    Item::new(
                        "k",
                        "All changes, but keep the staged ones here, too",
                        Act::Stash(Some("--keep-index")),
                    ),
                ];
                if staged {
                    items.push(Item::new(
                        "s",
                        "Only what is staged",
                        Act::Stash(Some("--staged")),
                    ));
                }
                self.ui.menu("Stash", items);
            }
            "D" => {
                let changed = work::discard_everything(files, false);
                let all = work::discard_everything(files, true);
                let mut items = vec![Item::new("c", "All changes", Act::Ask(changed))];
                if files.iter().any(File::is_new) {
                    items.push(Item::new("n", "All changes and new files", Act::Ask(all)));
                }
                self.ui.menu("Discard", items);
            }
            _ => {
                let Some(file) = self.file().cloned() else {
                    return false;
                };
                match name {
                    "space" if file.conflict => self.settle(&file),
                    "space" => self.run(work::toggle(&file)),
                    "d" if file.has_staged() && file.has_unstaged() => {
                        let items = vec![
                            Item::new(
                                "u",
                                "Only what is not staged",
                                Act::Ask(work::discard_unstaged(&file)),
                            ),
                            Item::new("a", "All changes", Act::Ask(work::discard(&file))),
                        ];
                        self.ui
                            .menu(format!("Discard changes in {}", file.path), items);
                    }
                    "d" => self.ask(work::discard(&file)),
                    "e" => self.edit(&file.path),
                    "y" => self.copy(&file.path),
                    _ => return false,
                }
            }
        }
        true
    }

    /// Opens a file in the user's editor, in a pane next to this one.
    fn edit(&mut self, path: &str) {
        let Some(repo) = &self.repo else {
            return;
        };
        let script = r#"exec ${VISUAL:-${EDITOR:-vi}} "$1""#;
        let command = ["sh", "-c", script, "sh", path];
        if let Err(e) = split(&self.id, Some(&repo.root), &command) {
            self.ui.complain(e);
        }
    }

    pub(super) fn copy(&mut self, text: &str) {
        match copy(text) {
            Ok(()) => self.ui.say(format!("Copied {text}")),
            Err(e) => self.ui.complain(e),
        }
    }

    pub(super) fn branch_command(&mut self, name: &str) -> bool {
        let this = self.this_ref().cloned();
        let is_tag = self.ui.panels[BRANCHES].tab() == 2;
        if name == "n" && is_tag {
            self.ui.type_in(
                "New tag for the current commit",
                "",
                false,
                Act::Tag("HEAD".into()),
            );
            return true;
        }
        let Some(this) = this else {
            return false;
        };
        let branch = self.now.status.branch.clone();
        let current = branch.unwrap_or_else(|| "the current commit".into());
        match name {
            "space" if this.current => self.ui.say("It is already checked out"),
            "space" if is_tag => self.ask(work::detach(&this.name)),
            "space" => self.run(work::checkout(&this, &self.now.refs)),
            "n" => {
                let title = format!("New branch from {}", this.name);
                self.ui.type_in(title, "", false, Act::Branch(this.name));
            }
            "f" if this.kind == Kind::Branch => match work::fast_forward(&this) {
                Some(run) => self.run(run),
                None => self.ui.complain("This branch has no upstream"),
            },
            "M" | "r" if this.current => self.ui.complain("This is the current branch"),
            "M" if !is_tag => self.ask(work::merge(&this.name, &current)),
            "r" if !is_tag => self.ask(work::rebase_onto(&this.name, &current)),
            "e" if this.kind == Kind::Branch => {
                let act = Act::Rename(this.name.clone());
                self.ui.type_in("New name", &this.name, false, act);
            }
            "d" if this.current => self.ui.complain("Check another branch out first"),
            "d" => self.ask(work::delete_ref(&this)),
            "u" if is_tag => {
                let remotes = &self.history.remotes;
                match remotes.iter().find(|r| *r == "origin").or(remotes.first()) {
                    Some(remote) => {
                        let ask = work::push_tag(remote, &this.name);
                        self.ask(ask);
                    }
                    None => self.ui.complain("This repository has no remote"),
                }
            }
            "y" => self.copy(&this.name),
            _ => return false,
        }
        true
    }

    pub(super) fn commit_command(&mut self, name: &str) -> bool {
        let Some(hash) = self.hash().map(String::from) else {
            return false;
        };
        let reflog = self.ui.panels[COMMITS].tab() == 1;
        match name {
            "space" => self.ask(work::detach(&hash)),
            "n" => {
                let title = format!("New branch from {}", short(&hash));
                self.ui.type_in(title, "", false, Act::Branch(hash));
            }
            "g" => {
                let run = |how: &str| Act::Run(work::reset(how, &hash));
                let items = vec![
                    Item::new("s", "Keep all changes, and stage them", run("--soft")),
                    Item::new("m", "Keep all changes in the files", run("--mixed")),
                    Item::new(
                        "h",
                        "Throw all changes away",
                        Act::Ask(work::reset_hard(&hash)),
                    ),
                ];
                self.ui
                    .menu(format!("Reset the branch to {}", short(&hash)), items);
            }
            "y" => self.copy(&hash),
            _ if reflog => return false,
            "T" => {
                let title = format!("Tag for {}", short(&hash));
                self.ui.type_in(title, "", false, Act::Tag(hash));
            }
            "c" => {
                if let Some(at) = self.marked.iter().position(|m| *m == hash) {
                    self.marked.remove(at);
                } else {
                    self.marked.push(hash);
                }
                self.fill_commits(None);
                self.ui.panels[COMMITS].rows_mut().step(1);
                self.look();
            }
            "v" if self.marked.is_empty() => self.ui.complain("Mark commits with c first"),
            "v" => {
                let hashes = std::mem::take(&mut self.marked);
                let hashes = match self.repo.as_ref().map(|r| r.oldest_first(&hashes)) {
                    Some(Ok(hashes)) => hashes,
                    Some(Err(e)) => {
                        self.marked = hashes;
                        self.ui.complain(e);
                        return true;
                    }
                    None => return true,
                };
                self.ask(work::cherry_pick(&hashes));
                self.fill_commits(None);
            }
            _ => return self.rewrite(name),
        }
        true
    }

    pub(super) fn rewrite(&mut self, name: &str) -> bool {
        let how = match name {
            "r" => None,
            "t" => None,
            "d" => Some(Rewrite::Drop),
            "s" => Some(Rewrite::Squash),
            "f" => Some(Rewrite::Fixup),
            "A" => Some(Rewrite::Amend),
            "ctrl+j" => Some(Rewrite::Earlier),
            "ctrl+k" => Some(Rewrite::Later),
            _ => return false,
        };
        let Some(at) = self.ui.panels[COMMITS].selected() else {
            return false;
        };
        let commits = &self.history.commits;
        let Some(this) = commits.get(at) else {
            return false;
        };
        if name == "t" {
            let ask = work::revert(this);
            self.ask(ask);
            return true;
        }
        if let Some(of) = &self.of {
            let text = format!("Check {of} out to change its commits");
            self.ui.complain(text);
            return true;
        }
        if self.now.operation.is_some() {
            self.ui
                .complain("Another operation waits. Press m to go on or to abort it.");
            return true;
        }
        let Some(how) = how else {
            let hash = this.hash.clone();
            let message = self
                .repo
                .as_ref()
                .and_then(|r| r.read(&["log", "-1", "--format=%B", &hash]).ok());
            let message = message.unwrap_or_default();
            let act = Act::Reword(hash);
            self.ui
                .type_in("New message", message.trim_end(), true, act);
            return true;
        };
        if how == Rewrite::Amend && !self.now.status.files.iter().any(File::has_staged) {
            self.ui.complain("Nothing is staged");
            return true;
        }
        match work::rewrite(commits, at, how) {
            Ok(ask) => self.ask(ask),
            Err(e) => self.ui.complain(e),
        }
        true
    }

    pub(super) fn stash_command(&mut self, name: &str) -> bool {
        let Some(at) = self.ui.panels[STASH].selected() else {
            return false;
        };
        match name {
            "space" => self.run(work::unstash(at, false)),
            "g" => self.run(work::unstash(at, true)),
            "d" => {
                let text = self.history.stashes.get(at).map(|e| e.text.clone());
                self.ask(work::drop_stash(at, &text.unwrap_or_default()));
            }
            _ => return false,
        }
        true
    }
}
