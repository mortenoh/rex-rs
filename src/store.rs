//! The library's own copy of each block's state.
//!
//! Rex 1.0.1 asks for a snapshot when the session's layout changes and when the
//! server stops, not when a block changes. And after `--block-plugin-reload` it
//! makes the blocks anew, without their snapshots. So the state is also written
//! here after every change.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde_json::Value;

use crate::log;

pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: Some(dir.into()),
        }
    }

    pub fn none() -> Self {
        Self { dir: None }
    }

    /// `REX_BLOCK_STATE_DIR`, else `rex-block` in the user's state folder.
    pub fn from_env() -> Self {
        let set = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = set("REX_BLOCK_STATE_DIR")
            .or_else(|| set("XDG_STATE_HOME").map(|d| d.join("rex-block")))
            .or_else(|| set("HOME").map(|d| d.join(".local/state/rex-block")));
        Self { dir }
    }

    pub fn load(&self, creator: &str, block: &str) -> Option<Value> {
        read(&self.path(creator, block)?)
    }

    pub fn save(&self, creator: &str, block: &str, state: &Value) {
        if let Some(path) = self.path(creator, block)
            && let Err(e) = write(&path, state)
        {
            log::line(&format!("cannot save {}: {e}", path.display()));
        }
    }

    /// Keeps a state that the program can no longer read, next to the new one.
    pub fn set_aside(&self, creator: &str, block: &str, state: &Value) {
        if let Some(path) = self.path(creator, block)
            && let Err(e) = write(&path.with_extension("old"), state)
        {
            log::line(&format!("cannot keep the old state: {e}"));
        }
    }

    pub fn forget(&self, creator: &str, block: &str) {
        if let Some(path) = self.path(creator, block) {
            let _ = fs::remove_file(path);
        }
    }

    fn path(&self, creator: &str, block: &str) -> Option<PathBuf> {
        let name: String = block
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Some(self.dir.as_ref()?.join(creator).join(name + ".json"))
    }
}

pub fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Leaves the old file as it was if the write fails half way.
pub fn write(path: &Path, state: &Value) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    fs::write(&part, state.to_string())?;
    fs::rename(part, path)
}
