use std::path::Path;
use std::time::{Duration, Instant};

use rex_block::files::{expand, shorten};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Job, Key, Method, Mouse, Spec};
use rex_widgets::panels::{Did, Keys, Panel, Panels};
use rex_widgets::{Ended, Rows, Runner, ansi};
use serde::{Deserialize, Serialize};

use crate::git::{Commit, File, History, Kind, Ref, Repo, Snapshot};
use crate::keys::{self, BRANCHES, COMMITS, FILES, STASH, STATUS};
use crate::patch::Patch;
use crate::rows::{colored, commit_row, dim, entry_row, file_row, limit, plain, ref_row, span};
use crate::work::{self, Ask, Run, short};

mod commands;
mod pick;

use pick::Pick;

/// How often to look for changes that were made elsewhere.
const LOOK: Duration = Duration::from_secs(3);
/// How soon to wake up while something is on its way, and otherwise.
const SOON: Duration = Duration::from_millis(15);
const SELDOM: Duration = Duration::from_millis(250);
/// How many repositories are remembered.
const RECENT: usize = 20;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    path: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct State {
    path: String,
    /// The repositories that were open, the last one first.
    recent: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
}

/// What a dialog leads to.
#[derive(Clone, Debug)]
enum Act {
    Run(Run),
    Ask(Ask),
    /// A command of the current panel, from the help.
    Key(&'static str),
    Open(String),
    Pull(&'static str),
    Path,
    Commit {
        stage: bool,
    },
    Reword(String),
    Stash(Option<&'static str>),
    StashName(Option<&'static str>),
    Branch(String),
    Rename(String),
    Tag(String),
    StageAndCommit,
}

/// What the view shows.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Nothing(String),
    File { file: File, staged: bool },
    Commit { hash: String, title: String },
    Log(String),
    Graph,
}

impl Target {
    /// Whether it is the same thing, although it may have changed.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File { file: a, staged: x }, Self::File { file: b, staged: y }) => {
                a.path == b.path && x == y
            }
            _ => self == other,
        }
    }
}

pub struct GitBlock {
    state: State,
    repo: Option<Repo>,
    problem: Option<String>,
    now: Snapshot,
    history: History,
    /// The branch or tag whose commits are listed, unless it is the current one.
    of: Option<String>,
    marked: Vec<String>,
    ui: Panels<Act>,
    opening: Option<Job<Repo>>,
    looking: Option<Job<Snapshot>>,
    looked: Instant,
    /// How long it took to look for changes the last time.
    effort: Duration,
    /// Look again at once.
    due: bool,
    shown: bool,
    target: Target,
    /// The target that is being read.
    reading: Option<(Target, Job<String>)>,
    /// The view is out of date.
    stale: bool,
    /// Which target the text in the view belongs to.
    visible: Option<Target>,
    patch: Option<Patch>,
    pick: Option<Pick>,
    runner: Runner,
    /// What the runner is doing.
    running: Option<Run>,
    /// This block, to open others next to it.
    id: String,
}

/// Replaces rows and keeps the same thing selected.
fn update(rows: &mut Rows, new: Vec<Line<'static>>, same: impl FnOnce(usize) -> Option<usize>) {
    let selected = rows.selected();
    rows.set(new);
    if let Some(i) = selected.and_then(same) {
        rows.select(i);
    }
}

impl GitBlock {
    fn open(&mut self, path: &str) {
        self.state.path = path.into();
        (self.repo, self.problem) = (None, None);
        (self.now, self.history) = (Snapshot::default(), History::default());
        (self.of, self.pick, self.patch) = (None, None, None);
        self.marked.clear();
        (self.looking, self.reading) = (None, None);
        let path = expand(path);
        self.opening = Some(Job::new(move || Repo::find(&path)));
        self.ui.set_focus(FILES);
        self.fill();
        self.look();
    }

    fn opened(&mut self) -> bool {
        let Some(result) = self.opening.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.opening = None;
        match result {
            Ok(repo) => {
                let path = shorten(&repo.root.to_string_lossy());
                self.state.path.clone_from(&path);
                self.state.recent.retain(|r| *r != path);
                self.state.recent.insert(0, path);
                self.state.recent.truncate(RECENT);
                self.repo = Some(repo);
                self.due = true;
            }
            Err(e) => self.problem = Some(e),
        }
        self.fill();
        self.look();
        true
    }

    /// Starts to look for changes if it is time to.
    fn refresh(&mut self) {
        let pause = LOOK.max(self.effort * 20);
        let late = self.shown && self.looked.elapsed() > pause;
        if self.looking.is_some() || self.runner.what().is_some() || !(self.due || late) {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let (of, mark) = (self.of.clone(), self.now.mark.clone());
        self.due = false;
        self.looking = Some(Job::new(move || repo.snapshot(of.as_deref(), &mark)));
    }

    /// Takes over what was found. Returns whether anything changed.
    fn refreshed(&mut self) -> bool {
        let Some(job) = &self.looking else {
            return false;
        };
        let Some(result) = job.poll() else {
            return false;
        };
        self.effort = job.age();
        self.looking = None;
        self.looked = Instant::now();
        let mut new = match result {
            Ok(new) => new,
            Err(e) => {
                let changed = self.problem.as_ref() != Some(&e);
                self.problem = Some(e);
                self.fill();
                self.look();
                return changed;
            }
        };
        let cured = self.problem.take().is_some();
        let history = new.history.take();
        // The content of a file may have changed although its state is the same.
        self.stale |= matches!(self.target, Target::File { .. });
        if new == self.now && history.is_none() && !cured {
            return false;
        }
        let old = std::mem::replace(&mut self.now, new);
        let old_history = match history {
            Some(history) => {
                self.stale |= !matches!(self.target, Target::Commit { .. });
                Some(std::mem::replace(&mut self.history, history))
            }
            None => None,
        };
        self.replace(&old, old_history.as_ref());
        self.look();
        true
    }

    /// Shows everything again and keeps the selections.
    fn replace(&mut self, old: &Snapshot, old_history: Option<&History>) {
        let files = &self.now.status.files;
        let rows = files.iter().map(file_row).collect();
        let list = self.ui.panels[FILES].page_mut(0);
        update(list, rows, |i| {
            let path = &old.status.files.get(i)?.path;
            files.iter().position(|f| f.path == *path)
        });
        for (page, kind) in [Kind::Branch, Kind::Remote, Kind::Tag]
            .into_iter()
            .enumerate()
        {
            let of = |refs: &'_ [Ref]| -> Vec<Ref> {
                refs.iter().filter(|r| r.kind == kind).cloned().collect()
            };
            let (before, after) = (of(&old.refs), of(&self.now.refs));
            let rows = after.iter().map(ref_row).collect();
            update(self.ui.panels[BRANCHES].page_mut(page), rows, |i| {
                // The current branch is the first one and stays selected if it changes.
                let name = &before.get(i).filter(|_| i > 0)?.name;
                after.iter().position(|r| r.name == *name)
            });
        }
        self.fill_commits(old_history);
        self.fill_status();
        self.hint();
    }

    fn fill_commits(&mut self, old: Option<&History>) {
        let History {
            commits,
            reflog,
            stashes,
            ..
        } = &self.history;
        let row = |c: &Commit| commit_row(c, self.marked.contains(&c.hash));
        let rows = commits.iter().map(row).collect();
        let place = |i: usize| match old {
            Some(old) => {
                // Somebody who looks at the newest commit wants to see the next one, too.
                let hash = &old.commits.get(i).filter(|_| i > 0)?.hash;
                commits.iter().position(|c| c.hash == *hash)
            }
            None => Some(i),
        };
        update(self.ui.panels[COMMITS].page_mut(0), rows, place);
        let rows = reflog.iter().map(|e| entry_row(e, true)).collect();
        update(self.ui.panels[COMMITS].page_mut(1), rows, Some);
        let rows = stashes.iter().map(|e| entry_row(e, false)).collect();
        update(self.ui.panels[STASH].page_mut(0), rows, Some);
        self.ui.panels[COMMITS].tabs[0] = match &self.of {
            Some(name) => format!("Commits of {name}"),
            None => "Commits".into(),
        };
    }

    fn fill(&mut self) {
        let old = Snapshot::default();
        self.replace(&old, None);
    }

    fn fill_status(&mut self) {
        let name = Path::new(&self.state.path).file_name();
        let name = name.map_or(self.state.path.clone(), |n| {
            n.to_string_lossy().into_owned()
        });
        let status = &self.now.status;
        let mut row = vec![Span::styled(name, Style::new().bold())];
        if self.repo.is_some() {
            let branch = match (&status.branch, &status.head) {
                (Some(branch), _) => branch.clone(),
                (None, Some(head)) => format!("{} (no branch)", short(head)),
                _ => "...".into(),
            };
            row.push(dim(" on "));
            row.push(span(branch, Color::Green));
        }
        if status.ahead > 0 {
            row.push(span(format!(" ↑{}", status.ahead), Color::Yellow));
        }
        if status.behind > 0 {
            row.push(span(format!(" ↓{}", status.behind), Color::Yellow));
        }
        if let Some(operation) = self.now.operation {
            row.push(span(format!(" {operation} waits, press m"), Color::Red));
        }
        self.ui.panels[STATUS].rows_mut().set(vec![row.into()]);
    }

    fn keys(&self) -> Keys {
        match &self.pick {
            Some(pick) if self.ui.is_in_view() => keys::lines(pick.staged),
            _ => keys::of(self.ui.focus(), self.ui.panel().tab()),
        }
    }

    fn hint(&mut self) {
        self.ui.hint(self.keys());
    }

    fn file(&self) -> Option<&File> {
        let i = self.ui.panels[FILES].selected()?;
        self.now.status.files.get(i)
    }

    /// The selected branch or tag.
    fn this_ref(&self) -> Option<&Ref> {
        let panel = &self.ui.panels[BRANCHES];
        let kind = [Kind::Branch, Kind::Remote, Kind::Tag][panel.tab()];
        let mut refs = self.now.refs.iter().filter(|r| r.kind == kind);
        refs.nth(panel.selected()?)
    }

    /// The hash of the selected commit, or of an older place of the branch.
    fn hash(&self) -> Option<&str> {
        let panel = &self.ui.panels[COMMITS];
        let i = panel.selected()?;
        if panel.tab() == 0 {
            self.history.commits.get(i).map(|c| c.hash.as_str())
        } else {
            self.history.reflog.get(i).map(|e| e.hash.as_str())
        }
    }

    /// What the view should show for the current selection.
    fn wanted(&self) -> Target {
        let nothing = |text: &str| Target::Nothing(text.into());
        if self.opening.is_some() {
            return nothing("Opening ...");
        }
        if let Some(problem) = &self.problem {
            return Target::Nothing(format!(
                "Cannot read {}\n\n{problem}\n\nPress o to open another folder.",
                self.state.path
            ));
        }
        let commit = |hash: &str, title: String| Target::Commit {
            hash: hash.into(),
            title,
        };
        match self.ui.focus() {
            STATUS => Target::Graph,
            FILES => match self.file() {
                Some(file) => Target::File {
                    staged: match (file.has_staged(), file.has_unstaged()) {
                        (true, true) => self.ui.view_tab() == 1,
                        (staged, _) => staged,
                    },
                    file: file.clone(),
                },
                None if self.now.mark.is_empty() => nothing(""),
                None => nothing("No file has changed."),
            },
            BRANCHES => match self.this_ref() {
                Some(r) => Target::Log(r.name.clone()),
                None => nothing(""),
            },
            COMMITS => match self.hash() {
                Some(hash) => commit(hash, format!("Commit {}", short(hash))),
                None => nothing("There are no commits yet."),
            },
            _ => {
                let at = self.ui.panels[STASH].selected();
                match at.and_then(|i| self.history.stashes.get(i)) {
                    Some(stash) => commit(&stash.hash, "Stash".into()),
                    None => nothing("Nothing is stashed. Press s in the files to do it."),
                }
            }
        }
    }

    /// Brings the view up to date with the selection.
    fn look(&mut self) {
        let both = |f: &File| f.has_staged() && f.has_unstaged();
        let tabs = self.ui.focus() == FILES && self.file().is_some_and(both);
        if tabs == self.ui.view_tabs.is_empty() {
            self.ui.view_tabs = match tabs {
                true => ["Unstaged changes", "Staged changes"]
                    .map(String::from)
                    .into(),
                false => Vec::new(),
            };
            self.ui.set_view_tab(0);
        }
        let wanted = self.wanted();
        if wanted != self.target {
            if !wanted.is_same(&self.target) {
                // Something else is selected, so there is nothing to choose from now.
                self.pick = None;
                self.patch = None;
                if self.ui.is_in_view() {
                    self.ui.leave_view();
                }
            }
            self.target = wanted;
            self.stale = true;
        }
        self.read();
    }

    /// Starts to read the target, unless something else is still being read.
    fn read(&mut self) {
        if !self.stale || self.reading.is_some() {
            return;
        }
        self.stale = false;
        let target = self.target.clone();
        let repo = match (&target, &self.repo) {
            (Target::Nothing(text), _) => {
                self.ui.view.show("", plain(text));
                self.visible = Some(target);
                return;
            }
            (_, None) => return,
            (_, Some(repo)) => repo.clone(),
        };
        let what = target.clone();
        let job = Job::new(move || {
            let text = match &what {
                Target::Nothing(_) => String::new(),
                Target::File { file, staged } => repo.diff(file, *staged)?,
                Target::Commit { hash, title } => {
                    if title == "Stash" {
                        let show = ["stash", "show", "-p", "--stat", "--include-untracked"];
                        let args = [&show[..], &["--color=always", hash]].concat();
                        repo.read(&args)?
                    } else {
                        let show = ["show", "--stat", "-p", "--color=always", "--no-ext-diff"];
                        let args = [&show[..], &["--diff-merges=first-parent", hash]].concat();
                        repo.read(&args)?
                    }
                }
                Target::Log(name) => log(&repo, &[name])?,
                Target::Graph => log(&repo, &["--exclude=refs/stash", "--all"])?,
            };
            Ok(limit(text))
        });
        self.reading = Some((target, job));
    }

    /// Shows what was read. Returns whether anything changed.
    fn has_read(&mut self) -> bool {
        let Some((target, result)) = self
            .reading
            .as_ref()
            .and_then(|(t, j)| Some((t.clone(), j.poll()?)))
        else {
            return false;
        };
        self.reading = None;
        if target != self.target {
            // The selection has moved on.
            self.stale = true;
            self.read();
            return false;
        }
        let title = match &target {
            Target::Nothing(_) => String::new(),
            Target::File { staged: true, .. } => "Staged changes".into(),
            Target::File { file, .. } if file.is_new() => "New file".into(),
            Target::File { file, .. } if file.conflict => "Conflict".into(),
            Target::File { .. } => "Unstaged changes".into(),
            Target::Commit { title, .. } => title.clone(),
            Target::Log(name) => format!("Commits of {name}"),
            Target::Graph => "All branches".into(),
        };
        let text = match result {
            Ok(text) => text,
            Err(e) => {
                self.ui.view.show(title, plain(&e));
                self.visible = None;
                return true;
            }
        };
        let lines = if let Target::File { file, .. } = &target {
            // A new file has nothing to stage a part of, and a conflict neither.
            let is_new = file.is_new() || file.conflict;
            self.patch = Patch::parse(&text).filter(|_| !is_new);
            colored(&text)
        } else {
            ansi(&text)
        };
        let same = self.visible.as_ref().is_some_and(|v| v.is_same(&target));
        if same && self.ui.view.lines() == lines {
            return false;
        }
        if same {
            self.ui.view.update(lines);
        } else {
            self.ui.view.show(title, lines);
        }
        self.visible = Some(target);
        self.pick_again();
        true
    }

    fn ask(&mut self, ask: Ask) {
        self.ui.ask(ask.title, ask.text, Act::Run(ask.run));
    }

    fn run(&mut self, run: Run) {
        let Some(repo) = &self.repo else {
            return;
        };
        if !self
            .runner
            .start(&run.what, work::programs(repo, &run.steps))
        {
            self.ui
                .complain("Another command is still running. Escape stops it.");
            return;
        }
        self.ui.busy = Some(format!("{} ...   escape: stop", run.what));
        self.running = Some(run);
        // What is being read now may be out of date when the command ends.
        self.looking = None;
    }

    /// Looks after the command that is running. Returns whether anything changed.
    fn work(&mut self) -> bool {
        let Some(ended) = self.runner.poll() else {
            return false;
        };
        self.ui.busy = None;
        self.due = true;
        let run = self.running.take();
        let (message, force) = run.map_or((None, None), |r| (r.message, r.force));
        match ended {
            Ended::Well { what, said } => {
                if message.is_some() {
                    self.ui.draft.clear();
                }
                if !["Staging", "Unstaging"].contains(&what.as_str()) {
                    let mut lines = said.lines().map(str::trim).rev();
                    let last = lines.find(|l| !l.is_empty());
                    self.ui.say(last.unwrap_or("Done"));
                }
            }
            Ended::Badly { what, text, error } => {
                self.ui.draft = message.unwrap_or(std::mem::take(&mut self.ui.draft));
                match force {
                    Some(force) if error.contains("not fully merged") => self.ask(*force),
                    _ => self.explain(&what, &text, &error),
                }
            }
        }
        true
    }

    /// Shows why a command failed.
    fn explain(&mut self, what: &str, text: &str, error: &str) {
        let mut lines = vec![dim(text).into(), Line::default()];
        lines.extend(ansi(error));
        if let Some(operation) = self.repo.as_ref().and_then(Repo::operation) {
            lines.push(Line::default());
            let text = format!("The {operation} waits for you. Press m to go on or to abort it.");
            lines.push(span(text, Color::Yellow).into());
        }
        self.ui.tell(format!("{what} failed"), lines);
    }

    fn stop(&mut self) {
        if let Some(what) = self.runner.stop() {
            if let Some(message) = self.running.take().and_then(|r| r.message) {
                self.ui.draft = message;
            }
            self.ui.busy = None;
            self.ui.complain(format!("{what} was stopped"));
            self.due = true;
        }
    }

    fn key(&mut self, key: &Key) -> bool {
        let name = Panels::<Act>::name(key);
        if key.is_down() && !self.ui.has_dialog() {
            if name == "escape" && self.runner.what().is_some() {
                self.stop();
                return true;
            }
            if self.ui.is_in_view() && self.pick_key(&name) {
                return true;
            }
        }
        match self.ui.key(key) {
            Did::None if key.action == "press" => self.command(&name),
            did => self.did(did),
        }
    }

    fn did(&mut self, did: Did<Act>) -> bool {
        match did {
            Did::None => return false,
            Did::Changed => self.hint(),
            Did::Moved => {
                self.look();
                self.hint();
            }
            Did::Open => self.enter(),
            Did::Back => self.back(),
            Did::Do(act, text) => self.act(act, text),
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        let had_dialog = self.ui.has_dialog();
        let did = self.ui.mouse(mouse);
        let changed = self.did(did);
        if !had_dialog && mouse.what == Click::Left && self.ui.is_in_view() {
            let line = self.ui.view.at_row(mouse.row);
            if self.pick.is_none() {
                self.choose(line);
            } else if let Some(line) = line {
                self.pick_near(line);
            }
        }
        changed
    }

    fn status(&self) -> Value {
        let status = &self.now.status;
        let files: Vec<_> = status
            .files
            .iter()
            .map(|f| {
                json!({
                    "path": f.path,
                    "staged": f.has_staged(),
                    "unstaged": f.has_unstaged(),
                    "new": f.is_new(),
                    "conflict": f.conflict,
                })
            })
            .collect();
        let last = self.history.commits.first().filter(|_| self.of.is_none());
        json!({
            "folder": self.repo.as_ref().map(|r| &r.root),
            "branch": status.branch,
            "commit": status.head,
            "subject": last.map(|c| &c.subject),
            "upstream": status.upstream,
            "ahead": status.ahead,
            "behind": status.behind,
            "waiting": self.now.operation,
            "files": files,
            "stashes": self.history.stashes.len(),
            "running": self.runner.what(),
            "error": self.problem,
        })
    }
}

/// A graph of commits, one per line.
fn log(repo: &Repo, of: &[&str]) -> Result<String, String> {
    let format = "--format=%C(yellow)%h%C(reset)%C(auto)%d%C(reset) %s %C(dim)%an, %ar%C(reset)";
    let args = ["log", "--graph", "--color=always", "-n", "300", format];
    repo.read(&[&args[..], of, &["--"]].concat())
}

impl Block for GitBlock {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        Spec::new(
            "demo.rust.git",
            "Git",
            "Shows a Git repository, and stages, commits, branches and rebases.",
        )
        .options(json!({
            "path": {"type": "string", "description": "A folder in the repository. Defaults to the home folder."},
        }))
        .mouse()
        .method(Method::new("open", "Show another repository.").args(json!({
            "path": {"type": "string", "description": "A folder in the repository."},
        })))
        .method(Method::new("refresh", "Look for changes now."))
        .method(
            Method::new("status", "Get the branch and the changed files.").returns_anything(),
        )
    }

    fn new(options: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        let state = saved.unwrap_or_default();
        let path = if state.path.is_empty() {
            options.path.unwrap_or_else(|| "~".into())
        } else {
            state.path.clone()
        };
        let panels = vec![
            Panel::new(&["Status"]).small(),
            Panel::new(&["Files"]),
            Panel::new(&["Branches", "Remotes", "Tags"]),
            Panel::new(&["Commits", "Reflog"]),
            Panel::new(&["Stash"]).small(),
        ];
        let mut block = Self {
            state,
            repo: None,
            problem: None,
            now: Snapshot::default(),
            history: History::default(),
            of: None,
            marked: Vec::new(),
            ui: Panels::new(panels),
            opening: None,
            looking: None,
            looked: Instant::now(),
            effort: Duration::ZERO,
            due: false,
            shown: true,
            target: Target::Nothing(String::new()),
            reading: None,
            stale: true,
            visible: None,
            patch: None,
            pick: None,
            runner: Runner::default(),
            running: None,
            id: cx.id().into(),
        };
        block.open(&path);
        cx.wake_in(SOON);
        Ok(block)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "open" => {
                let Open { path } = serde_json::from_value(args).map_err(Error::bad_request)?;
                if self.runner.what().is_some() {
                    return Err(Error::bad_request("a Git command is still running"));
                }
                self.open(&path);
            }
            "refresh" => self.due = true,
            "status" => return Ok(self.status()),
            _ => return Err(Error::method_not_found(method)),
        }
        cx.redraw();
        cx.wake_in(Duration::ZERO);
        Ok(json!({}))
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) => {
                let did = self.ui.paste(&text);
                self.did(did)
            }
            Event::Focus(true) => {
                // Something may have changed while the user was elsewhere.
                self.due = true;
                false
            }
            Event::Shown(shown) => {
                self.shown = shown;
                self.due |= shown;
                shown
            }
            _ => return,
        };
        if changed {
            cx.redraw();
        }
        cx.wake_in(Duration::ZERO);
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let mut changed = self.opened();
        changed |= self.work();
        changed |= self.refreshed();
        changed |= self.has_read();
        changed |= self.ui.tidy();
        self.refresh();
        self.read();
        if changed && self.shown {
            cx.redraw();
        }
        let reads = self.opening.is_some() || self.looking.is_some() || self.reading.is_some();
        cx.wake_in(match self.runner.age() {
            // A push may take long, and nobody needs to know at once.
            Some(age) if age > Duration::from_secs(1) => SOON * 6,
            Some(_) => SOON,
            None if reads => SOON,
            None => SELDOM,
        });
    }

    fn draw(&self, buffer: &mut Buffer) {
        self.ui.draw(buffer);
    }
}
