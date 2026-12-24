//! The Git commands behind each action.

use rex_block::process::Program;
use rex_widgets::typed;

use crate::git::{Commit, File, Kind, Ref, Repo};

/// One Git command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub args: Vec<String>,
    pub input: Option<String>,
    pub env: Vec<(&'static str, String)>,
}

/// Commands that run one after the other, until one of them fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// What the user reads meanwhile, such as `Pushing`.
    pub what: String,
    pub steps: Vec<Step>,
    /// What to ask if Git refuses because commits would be lost.
    pub force: Option<Box<Ask>>,
    /// The message to offer again if a commit fails.
    pub message: Option<String>,
}

/// A question that has to be answered before the commands run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub title: String,
    pub text: String,
    pub run: Run,
}

fn step<const N: usize>(args: [&str; N]) -> Step {
    Step {
        args: args.map(String::from).into(),
        ..Step::default()
    }
}

impl Step {
    fn more<'a>(mut self, args: impl IntoIterator<Item = &'a str>) -> Self {
        self.args.extend(args.into_iter().map(String::from));
        self
    }

    fn input(mut self, text: String) -> Self {
        self.input = Some(text);
        self
    }

    fn env(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.env.push((name, value.into()));
        self
    }

    /// The command as it would be typed.
    fn text(&self) -> String {
        typed("git", self.args.iter().map(String::as_str))
    }
}

impl Run {
    pub fn new(what: impl Into<String>, steps: Vec<Step>) -> Self {
        Self {
            what: what.into(),
            steps,
            force: None,
            message: None,
        }
    }

    pub fn ask(self, title: impl Into<String>, text: impl Into<String>) -> Ask {
        Ask {
            title: title.into(),
            text: text.into(),
            run: self,
        }
    }
}

/// The start of a hash, as Git shows it.
pub fn short(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

fn paths(file: &File) -> impl Iterator<Item = &str> {
    [Some(file.path.as_str()), file.from.as_deref()]
        .into_iter()
        .flatten()
}

/// Stages a file, or takes it out again if everything in it is staged.
pub fn toggle(file: &File) -> Run {
    if file.has_unstaged() || file.conflict {
        let step = step(["add", "--"]).more([file.path.as_str()]);
        Run::new("Staging", vec![step])
    } else {
        Run::new(
            "Unstaging",
            vec![step(["reset", "-q", "--"]).more(paths(file))],
        )
    }
}

pub fn stage_all() -> Run {
    Run::new("Staging", vec![step(["add", "--all"])])
}

pub fn unstage_all() -> Run {
    Run::new("Unstaging", vec![step(["reset", "-q"])])
}

/// Stages a part of a file, or takes it back.
pub fn apply(patch: String, staged: bool) -> Run {
    let step = step(["apply", "--cached", "--whitespace=nowarn"]);
    let (what, step) = if staged {
        ("Unstaging", step.more(["--reverse"]))
    } else {
        ("Staging", step)
    };
    Run::new(what, vec![step.more(["-"]).input(patch)])
}

/// Throws a part of the unstaged changes away.
pub fn discard_part(patch: String) -> Ask {
    let step = step(["apply", "--reverse", "--whitespace=nowarn", "-"]).input(patch);
    Run::new("Discarding", vec![step]).ask(
        "Discard lines",
        "Throw the selected changes away? This cannot be undone.",
    )
}

pub fn discard_unstaged(file: &File) -> Ask {
    let step = step(["checkout", "--"]).more([file.path.as_str()]);
    Run::new("Discarding", vec![step]).ask(
        "Discard unstaged changes",
        format!(
            "Throw the changes in {} away that are not staged? This cannot be undone.",
            file.path
        ),
    )
}

/// Brings a file back to the last commit. A new file is deleted.
pub fn discard(file: &File) -> Ask {
    let path = file.path.as_str();
    if file.is_new() {
        let steps = vec![step(["clean", "-fq", "--", path])];
        return Run::new("Deleting", steps).ask(
            "Delete file",
            format!("Delete {path}? Git has no copy of it, so this cannot be undone."),
        );
    }
    let added = file.staged == 'A' || file.unstaged == 'A';
    let reset = step(["reset", "-q", "--"]).more(paths(file));
    let clean = step(["clean", "-fq", "--", path]);
    let steps = match &file.from {
        Some(from) => vec![reset, step(["checkout", "--", from]), clean],
        None if added => vec![reset, clean],
        None => vec![step(["checkout", "HEAD", "--", path])],
    };
    let text = if added {
        format!("Delete {path}? It is not in any commit, so this cannot be undone.")
    } else {
        format!("Bring {path} back to the last commit? This cannot be undone.")
    };
    Run::new("Discarding", steps).ask("Discard all changes", text)
}

/// Brings all files back to the last commit.
pub fn discard_everything(files: &[File], new_too: bool) -> Ask {
    let new = files.iter().filter(|f| f.is_new()).count();
    let mut steps = vec![step(["reset", "-q", "--hard", "HEAD"])];
    let mut text = format!("Throw the changes in {} files away", files.len() - new);
    if new_too {
        steps.push(step(["clean", "-fdq"]));
        text += &format!(", and delete {new} new files");
    }
    Run::new("Discarding", steps).ask("Discard everything", text + "? This cannot be undone.")
}

/// Settles a conflict with one of the two versions.
pub fn take(file: &File, theirs: bool) -> Run {
    let side = if theirs { "--theirs" } else { "--ours" };
    let steps = vec![
        step(["checkout", side, "--", &file.path]),
        step(["add", "--", &file.path]),
    ];
    Run::new("Settling the conflict", steps)
}

pub fn commit(message: String, stage: bool) -> Run {
    let mut steps = Vec::new();
    if stage {
        steps.push(step(["add", "--all"]));
    }
    steps.push(step(["commit", "-F", "-"]).input(message.clone()));
    Run {
        message: Some(message),
        ..Run::new("Committing", steps)
    }
}

/// Adds the staged changes to the last commit.
pub fn amend(last: &Commit) -> Ask {
    let run = Run::new("Amending", vec![step(["commit", "--amend", "--no-edit"])]);
    let text = format!(
        "Add the staged changes to the last commit, \"{}\"?{}",
        last.subject,
        warning(std::slice::from_ref(last))
    );
    run.ask("Amend", text)
}

/// What to know before commits are replaced by new ones.
fn warning(commits: &[Commit]) -> &'static str {
    if commits.iter().any(|c| c.pushed) {
        " It is already on a remote, so you will have to force the next push."
    } else {
        ""
    }
}

/// Changes commits that are not the last one. The script edits the list of `git rebase`.
fn rebase(oldest: &Commit, script: &str) -> Step {
    let args = ["-c", "rebase.abbreviateCommands=false", "rebase", "-i"];
    let step = step(args).more(["--autostash", "--no-autosquash"]);
    let editor = format!("sed -i.bak -e '{script}'");
    onto(step, oldest).env("GIT_SEQUENCE_EDITOR", editor)
}

fn onto(step: Step, oldest: &Commit) -> Step {
    if oldest.parents == 0 {
        step.more(["--root"])
    } else {
        step.more([format!("{}^", oldest.hash).as_str()])
    }
}

/// A change to a commit in the list, where the newest one is the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewrite {
    Drop,
    /// Joins it with the one before, and keeps both messages or only the older one.
    Squash,
    Fixup,
    Later,
    Earlier,
    /// Adds the staged changes to it.
    Amend,
}

/// Why commits cannot be changed, if they cannot. `last` is the oldest one involved.
fn obstacle(commits: &[Commit], last: usize) -> Option<&'static str> {
    if last >= commits.len() {
        return Some("There is no older commit.");
    }
    let merge = commits[..=last].iter().any(|c| c.parents > 1);
    merge.then_some("There is a merge in between, which would get lost.")
}

pub fn rewrite(commits: &[Commit], at: usize, how: Rewrite) -> Result<Ask, &'static str> {
    let last = match how {
        Rewrite::Squash | Rewrite::Fixup | Rewrite::Earlier => at + 1,
        _ => at,
    };
    if let Some(why) = obstacle(commits, last) {
        return Err(why);
    }
    if how == Rewrite::Later && at == 0 {
        return Err("This is the newest commit.");
    }
    let (this, oldest) = (&commits[at], &commits[last]);
    let line = |c: &Commit| format!("/^pick {}/", short(&c.hash));
    let swap = |older: &Commit, newer: &Commit| {
        // The list has the oldest commit first. The line is kept until after the next.
        format!("{}{{h;d;}}' -e '{}{{G;}}", line(older), line(newer))
    };
    let word = |word: &str| format!("{}s/^pick/{word}/", line(this));
    let name = format!("\"{}\"", this.subject);
    let below = format!("\"{}\"", oldest.subject);
    let warning = warning(&commits[..=last]);
    let (what, title, text, script) = match how {
        Rewrite::Drop => (
            "Dropping",
            "Drop commit",
            format!("Remove {name} and its changes from the branch? The reflog keeps the commit."),
            word("drop"),
        ),
        Rewrite::Squash => (
            "Squashing",
            "Squash",
            format!("Join {name} with {below}, and keep both messages?"),
            word("squash"),
        ),
        Rewrite::Fixup => (
            "Squashing",
            "Fix up",
            format!("Join {name} with {below}, and keep only the older message?"),
            word("fixup"),
        ),
        Rewrite::Later => (
            "Moving",
            "Move commit",
            format!("Move {name} up by one?"),
            swap(this, &commits[at - 1]),
        ),
        Rewrite::Earlier => (
            "Moving",
            "Move commit",
            format!("Move {name} down by one?"),
            swap(oldest, this),
        ),
        Rewrite::Amend => {
            let fixup = step(["commit"]).more([format!("--fixup={}", this.hash).as_str()]);
            let args = ["rebase", "-i", "--autosquash", "--autostash"];
            let rebase = onto(step(args), this).env("GIT_SEQUENCE_EDITOR", "true");
            let text = format!("Add the staged changes to {name}?{warning}");
            return Ok(Run::new("Amending", vec![fixup, rebase]).ask("Amend", text));
        }
    };
    let run = Run::new(what, vec![rebase(oldest, &script)]);
    Ok(run.ask(title, text + warning))
}

/// Gives a commit another message.
pub fn reword(commits: &[Commit], at: usize, message: String) -> Result<Run, &'static str> {
    if at == 0 {
        let step = step(["commit", "--amend", "--only", "--allow-empty", "-F", "-"]);
        return Ok(Run::new("Rewording", vec![step.input(message)]));
    }
    if let Some(why) = obstacle(commits, at) {
        return Err(why);
    }
    let this = &commits[at];
    let script = format!("/^pick {}/s/^pick/reword/", short(&this.hash));
    // Git adds the name of the file with the message to the end of the command.
    let step = rebase(this, &script)
        .env("GIT_EDITOR", "printf '%s\\n' \"$REX_MESSAGE\" >")
        .env("REX_MESSAGE", message);
    Ok(Run::new("Rewording", vec![step]))
}

pub fn revert(commit: &Commit) -> Ask {
    let mut step = step(["revert", "--no-edit"]);
    if commit.parents > 1 {
        step = step.more(["--mainline", "1"]);
    }
    let run = Run::new("Reverting", vec![step.more([commit.hash.as_str()])]);
    let text = format!("Make a new commit that takes \"{}\" back?", commit.subject);
    run.ask("Revert", text)
}

/// Copies commits to the current branch, the oldest first.
pub fn cherry_pick(hashes: &[String]) -> Ask {
    let step = step(["cherry-pick"]).more(hashes.iter().map(String::as_str));
    let text = format!("Copy {} commits to the current branch?", hashes.len());
    Run::new("Copying commits", vec![step]).ask("Cherry-pick", text)
}

pub fn reset(how: &str, hash: &str) -> Run {
    Run::new("Resetting", vec![step(["reset", how, hash])])
}

pub fn reset_hard(hash: &str) -> Ask {
    let text = format!(
        "Go back to {} and throw all changes in the files away? Changes that are not \
         committed cannot be brought back.",
        short(hash)
    );
    reset("--hard", hash).ask("Reset", text)
}

pub fn detach(name: &str) -> Ask {
    let run = Run::new("Checking out", vec![step(["switch", "--detach", name])]);
    let text = format!(
        "Check {} out without a branch? New commits then need a branch to stay.",
        if name.len() == 40 { short(name) } else { name }
    );
    run.ask("Check out", text)
}

/// Changes to a branch. For one that is only on a remote, it makes a local one.
pub fn checkout(to: &Ref, refs: &[Ref]) -> Run {
    let step = match (to.kind, to.name.split_once('/')) {
        (Kind::Remote, Some((_, local))) => {
            let exists = |r: &Ref| r.kind == Kind::Branch && r.name == local;
            if refs.iter().any(exists) {
                step(["switch", local])
            } else {
                step(["switch", "--track", &to.name])
            }
        }
        _ => step(["switch", &to.name]),
    };
    Run::new("Switching", vec![step])
}

pub fn new_branch(name: &str, from: &str) -> Run {
    let step = step(["switch", "--no-track", "-c", name]).more([from]);
    Run::new("Making a branch", vec![step])
}

pub fn rename_branch(old: &str, new: &str) -> Run {
    Run::new("Renaming", vec![step(["branch", "-m", old, new])])
}

pub fn delete_ref(this: &Ref) -> Ask {
    let name = this.name.as_str();
    match this.kind {
        Kind::Branch => {
            let run = |flag: &str| Run::new("Deleting", vec![step(["branch", flag, name])]);
            let force = run("-D").ask(
                "Delete branch",
                format!("{name} has commits that were not merged. Delete it anyway?"),
            );
            let run = Run {
                force: Some(Box::new(force)),
                ..run("-d")
            };
            run.ask("Delete branch", format!("Delete the branch {name}?"))
        }
        Kind::Remote => {
            let (remote, branch) = name.split_once('/').unwrap_or(("origin", name));
            let run = Run::new(
                "Deleting",
                vec![step(["push", remote, "--delete"]).more([branch])],
            );
            let text = format!("Delete the branch {branch} on {remote}, for everybody?");
            run.ask("Delete remote branch", text)
        }
        Kind::Tag => {
            let run = Run::new("Deleting", vec![step(["tag", "-d", name])]);
            run.ask("Delete tag", format!("Delete the tag {name} here?"))
        }
    }
}

pub fn merge(name: &str, into: &str) -> Ask {
    let run = Run::new("Merging", vec![step(["merge", "--no-edit", name])]);
    run.ask("Merge", format!("Merge {name} into {into}?"))
}

pub fn rebase_onto(name: &str, branch: &str) -> Ask {
    let run = Run::new("Rebasing", vec![step(["rebase", "--autostash", name])]);
    let text = format!("Put the commits of {branch} on top of {name}? They become new commits.");
    run.ask("Rebase", text)
}

pub fn tag(name: &str, at: &str) -> Run {
    Run::new("Tagging", vec![step(["tag", name, at])])
}

pub fn push_tag(remote: &str, name: &str) -> Ask {
    let to = format!("refs/tags/{name}");
    let run = Run::new("Pushing", vec![step(["push", remote, &to])]);
    run.ask("Push tag", format!("Push the tag {name} to {remote}?"))
}

/// Brings a branch up to its upstream, without checking it out.
pub fn fast_forward(branch: &Ref) -> Option<Run> {
    let [_, remote, there] = branch.upstream.as_ref()?;
    let step = if branch.current {
        step(["pull", "--ff-only"])
    } else {
        step(["fetch", remote, &format!("{there}:{}", branch.name)])
    };
    Some(Run::new(format!("Updating {}", branch.name), vec![step]))
}

pub fn push(branch: &str, upstream: bool, remote: &str) -> Run {
    let step = if upstream {
        step(["push"])
    } else {
        step(["push", "--set-upstream", remote, branch])
    };
    Run::new("Pushing", vec![step])
}

pub fn force_push(behind: u32) -> Ask {
    let run = Run::new("Pushing", vec![step(["push", "--force-with-lease"])]);
    let text = format!(
        "The remote branch has {behind} commits that are missing here. Replace them with \
         yours?"
    );
    run.ask("Force push", text)
}

pub fn pull(how: Option<&str>) -> Run {
    Run::new("Pulling", vec![step(["pull"]).more(how)])
}

pub fn fetch() -> Run {
    Run::new("Fetching", vec![step(["fetch", "--all"])])
}

pub fn stash(message: &str, how: Option<&str>) -> Run {
    let mut step = step(["stash", "push"]).more(how);
    if !message.trim().is_empty() {
        step = step.more(["-m", message]);
    }
    Run::new("Stashing", vec![step])
}

pub fn unstash(at: usize, pop: bool) -> Run {
    let verb = if pop { "pop" } else { "apply" };
    let name = format!("stash@{{{at}}}");
    Run::new("Applying the stash", vec![step(["stash", verb, &name])])
}

pub fn drop_stash(at: usize, text: &str) -> Ask {
    let name = format!("stash@{{{at}}}");
    let run = Run::new("Dropping", vec![step(["stash", "drop", &name])]);
    let text = format!("Delete the stash \"{text}\"? Its changes would be lost.");
    run.ask("Drop stash", text)
}

/// Goes on with an operation that waits, or ends it.
pub fn operate(operation: &str, how: &str) -> Run {
    let what = format!("{operation} {how}");
    let how = format!("--{how}");
    Run::new(what, vec![step([operation, &how])])
}

/// The commands for this repository, with the text that the user reads.
pub fn programs(repo: &Repo, steps: &[Step]) -> Vec<(String, Program)> {
    let program = |step: &Step| {
        // `git branch` answers in the language of the user otherwise, and the block
        // has to understand why it refuses to delete a branch.
        let mut program = repo.git(&step.args).env("LC_MESSAGES", "C");
        for (name, value) in &step.env {
            program = program.env(name, value);
        }
        match &step.input {
            Some(text) => program.input(text.clone()),
            None => program,
        }
    };
    steps.iter().map(|s| (s.text(), program(s))).collect()
}
