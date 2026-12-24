//! The keys of each panel, for the help and for the last row.

use rex_widgets::panels::Keys;

pub const STATUS: usize = 0;
pub const CONTAINERS: usize = 1;
pub const IMAGES: usize = 2;
pub const VOLUMES: usize = 3;
pub const NETWORKS: usize = 4;

/// The keys that work in every panel.
pub const COMMON: Keys = &[
    ("D", "clean up: remove what is not used"),
    ("R", "refresh"),
    ("@", "show the Docker commands that ran"),
];

pub fn of(panel: usize, tab: usize) -> Keys {
    match (panel, tab) {
        (STATUS, _) => &[],
        (CONTAINERS, 0) => &[
            ("s", "start or stop"),
            ("r", "restart"),
            ("e", "open a shell in a new pane"),
            ("enter", "read the log"),
            ("d", "remove"),
            ("u", "pause or go on"),
            ("x", "kill"),
            ("o", "open its port in the browser"),
            ("a", "show or hide stopped containers"),
            ("t", "show or hide the time in the log"),
            ("y", "copy the ID"),
        ],
        (CONTAINERS, _) => &[
            ("s", "start or stop"),
            ("r", "restart"),
            ("u", "bring up"),
            ("d", "take down"),
            ("enter", "read the log"),
            ("t", "show or hide the time in the log"),
            ("y", "copy the name"),
        ],
        (IMAGES, _) => &[
            ("d", "remove"),
            ("e", "open a shell in a new container"),
            ("p", "pull a newer version"),
            ("enter", "read the details"),
            ("y", "copy the ID"),
        ],
        _ => &[
            ("d", "remove"),
            ("enter", "read the details"),
            ("y", "copy the name"),
        ],
    }
}
