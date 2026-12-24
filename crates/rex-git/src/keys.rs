//! The keys of each panel, for the help and for the last row.

use rex_widgets::panels::Keys;

pub const STATUS: usize = 0;
pub const FILES: usize = 1;
pub const BRANCHES: usize = 2;
pub const COMMITS: usize = 3;
pub const STASH: usize = 4;

/// The keys that work in every panel.
pub const COMMON: Keys = &[
    ("p", "pull"),
    ("P", "push"),
    ("F", "fetch"),
    ("m", "continue or abort a merge or rebase"),
    ("o", "open another repository"),
    ("R", "refresh"),
    ("@", "show the Git commands that ran"),
];

pub fn of(panel: usize, tab: usize) -> Keys {
    match (panel, tab) {
        (STATUS, _) => &[("enter", "recent repositories")],
        (FILES, _) => &[
            ("space", "stage or unstage"),
            ("a", "stage or unstage all"),
            ("enter", "choose single lines"),
            ("c", "commit"),
            ("A", "amend the last commit"),
            ("d", "discard changes"),
            ("e", "edit in a new pane"),
            ("D", "discard everything"),
            ("s", "stash"),
            ("y", "copy the path"),
        ],
        (BRANCHES, 0) => &[
            ("space", "check out"),
            ("enter", "show its commits"),
            ("n", "new branch"),
            ("f", "update from upstream"),
            ("M", "merge into the current branch"),
            ("r", "rebase the current branch onto it"),
            ("e", "rename"),
            ("d", "delete"),
            ("y", "copy the name"),
        ],
        (BRANCHES, 1) => &[
            ("space", "check out"),
            ("enter", "show its commits"),
            ("n", "new branch from it"),
            ("M", "merge into the current branch"),
            ("r", "rebase the current branch onto it"),
            ("d", "delete on the remote"),
            ("y", "copy the name"),
        ],
        (BRANCHES, _) => &[
            ("space", "check out"),
            ("enter", "show its commits"),
            ("n", "new tag"),
            ("u", "push the tag"),
            ("d", "delete"),
            ("y", "copy the name"),
        ],
        (COMMITS, 0) => &[
            ("enter", "read the changes"),
            ("r", "reword"),
            ("s", "squash into the one below"),
            ("f", "fix up the one below"),
            ("d", "drop"),
            ("A", "add the staged changes to it"),
            ("ctrl+j", "move down"),
            ("ctrl+k", "move up"),
            ("t", "revert"),
            ("c", "mark for copying"),
            ("v", "paste the marked commits"),
            ("g", "reset to it"),
            ("space", "check out"),
            ("n", "new branch from it"),
            ("T", "tag it"),
            ("y", "copy the hash"),
        ],
        (COMMITS, _) => &[
            ("enter", "read the changes"),
            ("g", "reset to it"),
            ("space", "check out"),
            ("n", "new branch from it"),
            ("y", "copy the hash"),
        ],
        _ => &[
            ("space", "apply"),
            ("g", "apply and drop"),
            ("d", "drop"),
            ("enter", "read the changes"),
        ],
    }
}

/// The keys for choosing lines of a file.
pub fn lines(staged: bool) -> Keys {
    if staged {
        &[
            ("space", "unstage"),
            ("a", "single lines or whole changes"),
            ("v", "select several lines"),
            ("escape", "back"),
        ]
    } else {
        &[
            ("space", "stage"),
            ("a", "single lines or whole changes"),
            ("v", "select several lines"),
            ("d", "discard"),
            ("escape", "back"),
        ]
    }
}
