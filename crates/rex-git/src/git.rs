//! Reads the state of a repository.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use rex_block::process::Program;

/// How many commits are listed.
const COMMITS: &str = "500";
/// The longest diff to show, in bytes.
pub const LONGEST: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    /// The top folder of the files.
    pub root: PathBuf,
    /// Where Git keeps its own files.
    pub dir: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// The earlier path of a file that was moved.
    pub from: Option<String>,
    /// What is staged, and what is not, with the letters that Git uses.
    pub staged: char,
    pub unstaged: char,
    pub conflict: bool,
}

impl File {
    pub fn is_new(&self) -> bool {
        self.staged == '?'
    }

    pub fn has_staged(&self) -> bool {
        !self.conflict && !matches!(self.staged, '.' | '?')
    }

    pub fn has_unstaged(&self) -> bool {
        self.unstaged != '.'
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The hash of the current commit, unless there is none yet.
    pub head: Option<String>,
    /// The current branch, unless a commit is checked out directly.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<File>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Branch,
    Remote,
    Tag,
}

/// A branch or a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub kind: Kind,
    pub name: String,
    pub current: bool,
    pub hash: String,
    /// The name of the upstream, its remote, and the name that it has there.
    pub upstream: Option<[String; 3]>,
    /// Such as `ahead 1, behind 2`, or `gone`.
    pub track: String,
    pub time: u64,
    pub subject: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub parents: usize,
    pub author: String,
    pub time: u64,
    pub refs: String,
    pub subject: String,
    /// Whether any remote has it.
    pub pushed: bool,
}

/// An older place of the current commit, or a stash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub hash: String,
    pub time: u64,
    pub text: String,
}

/// What only changes together with a branch or the current commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub commits: Vec<Commit>,
    pub reflog: Vec<Entry>,
    pub stashes: Vec<Entry>,
    pub remotes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub status: Status,
    pub refs: Vec<Ref>,
    /// An operation that waits for the user, such as `rebase`.
    pub operation: Option<&'static str>,
    /// Missing if nothing in it can have changed since the last time.
    pub history: Option<History>,
    /// Tells when the history has to be read again.
    pub mark: String,
}

impl Repo {
    /// Finds the repository that contains a folder or a file.
    pub fn find(path: &Path) -> Result<Self, String> {
        let folder = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        if !folder.is_dir() {
            return Err("There is no such folder.".into());
        }
        let args = ["rev-parse", "--absolute-git-dir", "--show-toplevel"];
        let text = Program::new("git")?.args(args).dir(folder).run()?;
        let text = text.result()?;
        let mut lines = text.lines().map(PathBuf::from);
        match (lines.next(), lines.next()) {
            (Some(dir), Some(root)) => Ok(Self { root, dir }),
            _ => Err("It has no files of its own.".into()),
        }
    }

    pub fn git(&self, args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Program {
        let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let has_paths = args.iter().any(|a| a == "--");
        let program = Program::new("git").expect("it was found before");
        let program = program
            .args(["-c", "core.quotePath=false"])
            .args(args)
            .dir(&self.root)
            // A block has no terminal where Git could ask for anything.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_PAGER", "cat");
        // A name such as `[id].txt` is not meant as a pattern. This setting also reaches
        // the commands that Git runs itself, and breaks those of `git stash`.
        if has_paths {
            program.env("GIT_LITERAL_PATHSPECS", "1")
        } else {
            program
        }
    }

    /// Runs a command that only reads, without getting in the way of others.
    pub fn read(&self, args: &[&str]) -> Result<String, String> {
        let program = self.git(args).env("GIT_OPTIONAL_LOCKS", "0");
        program.run()?.result()
    }

    /// Puts commits from any branch in the order in which they were made.
    pub fn oldest_first(&self, hashes: &[String]) -> Result<Vec<String>, String> {
        let order = |not: &[&str]| {
            let args = ["rev-list", "--topo-order", "--reverse"].into_iter();
            let args = args.chain(hashes.iter().map(String::as_str));
            self.read(&args.chain(not.iter().copied()).collect::<Vec<_>>())
        };
        // Commits of the current branch are rarely copied, and it may have very many.
        let mut text = order(&["--not", "HEAD"])?;
        if hashes.iter().any(|h| !text.contains(h.as_str())) {
            text = order(&[])?;
        }
        let is_wanted = |l: &&str| hashes.iter().any(|h| h == l);
        Ok(text.lines().filter(is_wanted).map(String::from).collect())
    }

    /// An operation that was started and not finished.
    pub fn operation(&self) -> Option<&'static str> {
        [
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ]
        .into_iter()
        .find(|(file, _)| self.dir.join(file).exists())
        .map(|(_, name)| name)
    }

    /// Reads everything. `of` is the branch whose commits are listed, and `mark` that of
    /// the last snapshot.
    pub fn snapshot(&self, of: Option<&str>, mark: &str) -> Result<Snapshot, String> {
        let (status, refs) = thread::scope(|s| {
            let refs = s.spawn(|| self.read(&["for-each-ref", REFS, "--sort=-creatordate"]));
            let untracked = "--untracked-files=all";
            let status = self.read(&["status", "--porcelain=v2", "--branch", "-z", untracked]);
            (
                status,
                refs.join().unwrap_or_else(|_| Err("no refs".into())),
            )
        });
        let (status, refs) = (parse_status(&status?), refs?);
        let new = format!("{:?} {:?} {of:?}\n{refs}", status.head, status.branch);
        let history = if new == mark {
            None
        } else {
            Some(self.history(of, status.head.is_some()))
        };
        Ok(Snapshot {
            status,
            refs: parse_refs(&refs),
            operation: self.operation(),
            history,
            mark: new,
        })
    }

    fn history(&self, of: Option<&str>, any: bool) -> History {
        // All of these fail in a repository without commits.
        let read = |args: &[&str]| self.read(args).unwrap_or_default();
        let of = of.unwrap_or("HEAD");
        thread::scope(|s| {
            let format = "--format=%H%x00%P%x00%an%x00%ct%x00%D%x00%s";
            let commits = s.spawn(move || read(&["log", "-n", COMMITS, format, of, "--"]));
            let new = ["rev-list", "-n", COMMITS, of, "--not", "--remotes", "--"];
            let new = s.spawn(move || read(&new));
            let format = "--format=%H%x00%ct%x00%gs";
            let reflog = s.spawn(move || read(&["log", "-g", "-n", "200", format, "HEAD", "--"]));
            let stashes = s.spawn(move || read(&["stash", "list", format]));
            let remotes = read(&["remote"]);
            let new = new.join().unwrap_or_default();
            let new: std::collections::HashSet<_> = new.lines().collect();
            let mut commits = parse_commits(&commits.join().unwrap_or_default());
            for commit in &mut commits {
                commit.pushed = !new.contains(commit.hash.as_str());
            }
            if !any {
                commits.clear();
            }
            History {
                commits,
                reflog: parse_entries(&reflog.join().unwrap_or_default()),
                stashes: parse_entries(&stashes.join().unwrap_or_default()),
                remotes: remotes.lines().map(String::from).collect(),
            }
        })
    }

    /// The changes in a file.
    pub fn diff(&self, file: &File, staged: bool) -> Result<String, String> {
        let mut args = vec!["diff", "--no-ext-diff", "--no-color"];
        if file.is_new() {
            args.extend(["--no-index", "--", "/dev/null", &file.path]);
            // Git calls it a failure if two files are different.
            let output = self.git(args).run()?;
            return if output.out.is_empty() && !output.err.is_empty() {
                Err(output.err)
            } else {
                Ok(output.out)
            };
        }
        if staged {
            args.push("--cached");
        }
        args.extend(["--", &file.path]);
        args.extend(file.from.as_deref());
        self.read(&args)
    }
}

const REFS: &str = "--format=%(HEAD)%00%(refname)%00%(objectname)%00%(upstream:short)%00\
    %(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track,nobracket)%00\
    %(creatordate:unix)%00%(subject)%00%(symref)";

fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut parts = text.split_terminator('\0');
    while let Some(part) = parts.next() {
        let (kind, rest) = part.split_once(' ').unwrap_or((part, ""));
        let mut letters = rest.chars();
        let letters = (letters.next(), letters.next());
        let mut file = File {
            staged: letters.0.unwrap_or('.'),
            unstaged: letters.1.unwrap_or('.'),
            ..File::default()
        };
        // The path comes last and may contain spaces.
        let path = |fields: usize| rest.splitn(fields, ' ').last().unwrap_or_default();
        match kind {
            "#" => {
                let (name, value) = rest.split_once(' ').unwrap_or((rest, ""));
                match name {
                    "branch.oid" => {
                        status.head = Some(value.into()).filter(|v| v != "(initial)");
                    }
                    "branch.head" => {
                        status.branch = Some(value.into()).filter(|v| v != "(detached)");
                    }
                    "branch.upstream" => status.upstream = Some(value.into()),
                    "branch.ab" => {
                        let mut counts = value.split(' ').map(|c| c[1..].parse().unwrap_or(0));
                        status.ahead = counts.next().unwrap_or(0);
                        status.behind = counts.next().unwrap_or(0);
                    }
                    _ => {}
                }
                continue;
            }
            "1" => file.path = path(8).into(),
            "2" => {
                file.path = path(9).into();
                file.from = parts.next().map(String::from);
                if [file.staged, file.unstaged].contains(&'C') {
                    // The original of a copy has not changed, so this is just a new file.
                    file.from = None;
                    let new = |c: char| if c == 'C' { 'A' } else { c };
                    (file.staged, file.unstaged) = (new(file.staged), new(file.unstaged));
                }
            }
            "u" => {
                file.path = path(10).into();
                file.conflict = true;
            }
            "?" => {
                file.path = rest.into();
                (file.staged, file.unstaged) = ('?', '?');
            }
            _ => continue,
        }
        status.files.push(file);
    }
    status.files.sort_by(|a, b| a.path.cmp(&b.path));
    status
}

fn parse_refs(text: &str) -> Vec<Ref> {
    let parse = |line: &str| {
        let f: Vec<_> = line.split('\0').collect();
        // A symbolic one, such as origin/HEAD, only repeats another.
        if f.len() < 10 || !f[9].is_empty() {
            return None;
        }
        let kinds = [
            ("refs/heads/", Kind::Branch),
            ("refs/remotes/", Kind::Remote),
            ("refs/tags/", Kind::Tag),
        ];
        let mut kinds = kinds.into_iter();
        let (name, kind) = kinds.find_map(|(p, k)| Some((f[1].strip_prefix(p)?, k)))?;
        let there = f[5].trim_start_matches("refs/heads/");
        Some(Ref {
            kind,
            name: name.into(),
            current: f[0] == "*",
            hash: f[2].into(),
            upstream: (!f[3].is_empty()).then(|| [f[3], f[4], there].map(String::from)),
            track: f[6].into(),
            time: f[7].parse().unwrap_or(0),
            subject: f[8].into(),
        })
    };
    let mut refs: Vec<_> = text.lines().filter_map(parse).collect();
    // The current branch comes first, and the others stay sorted by age.
    refs.sort_by_key(|r| !r.current);
    refs
}

fn parse_commits(text: &str) -> Vec<Commit> {
    let parse = |line: &str| {
        let f: Vec<_> = line.splitn(6, '\0').collect();
        (f.len() == 6).then(|| Commit {
            hash: f[0].into(),
            parents: f[1].split_whitespace().count(),
            author: f[2].into(),
            time: f[3].parse().unwrap_or(0),
            refs: f[4].into(),
            subject: f[5].into(),
            pushed: false,
        })
    };
    text.lines().filter_map(parse).collect()
}

fn parse_entries(text: &str) -> Vec<Entry> {
    let parse = |line: &str| {
        let f: Vec<_> = line.splitn(3, '\0').collect();
        (f.len() == 3).then(|| Entry {
            hash: f[0].into(),
            time: f[1].parse().unwrap_or(0),
            text: f[2].into(),
        })
    };
    text.lines().filter_map(parse).collect()
}

/// How long ago something was, such as `3d`.
pub fn ago(time: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = now.map_or(0, |n| n.as_secs()).saturating_sub(time);
    let (minute, hour, day) = (60, 3600, 86400);
    match seconds {
        s if s < minute => format!("{s}s"),
        s if s < hour => format!("{}m", s / minute),
        s if s < day => format!("{}h", s / hour),
        s if s < 14 * day => format!("{}d", s / day),
        s if s < 60 * day => format!("{}w", s / (7 * day)),
        s if s < 730 * day => format!("{}mo", s / (30 * day)),
        s => format!("{}y", s / (365 * day)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_status() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0\
            # branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 a b src/with space.rs\0\
            2 R. N... 100644 100644 100644 a b R100 new name\0old name\0\
            u UU N... 1 2 3 4 a b c both\0? extra\0";
        let status = parse_status(text);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        let paths: Vec<_> = status.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["both", "extra", "new name", "src/with space.rs"]);
        let [both, extra, new, src] = &status.files[..] else {
            panic!()
        };
        assert!(both.conflict && !both.has_staged());
        assert!(extra.is_new() && extra.has_unstaged() && !extra.has_staged());
        assert_eq!(new.from.as_deref(), Some("old name"));
        assert!(new.has_staged() && !new.has_unstaged());
        assert!(!src.has_staged() && src.has_unstaged());
        let empty = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(empty.head, None);
    }

    #[test]
    fn sorts_branches_with_the_current_one_first() {
        let line = |head: &str, name: &str, to: &str| {
            format!("{head}\0{name}\0abc\0origin/x\0origin\0refs/heads/x\0ahead 1\x000\0s\0{to}\n")
        };
        let text = line(" ", "refs/heads/a", "")
            + &line("*", "refs/heads/b", "")
            + &line(" ", "refs/remotes/origin/HEAD", "refs/remotes/origin/b")
            + &line(" ", "refs/tags/v1", "");
        let refs = parse_refs(&text);
        let names: Vec<_> = refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "v1"]);
        let upstream = refs[0].upstream.clone().unwrap();
        assert_eq!(upstream, ["origin/x", "origin", "x"]);
    }

    #[test]
    fn tells_how_old_something_is() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let old = |seconds: u64| ago(now.as_secs() - seconds);
        assert_eq!(old(7200), "2h");
        assert_eq!(old(86400 * 3), "3d");
        assert_eq!(old(86400 * 800), "2y");
    }
}
