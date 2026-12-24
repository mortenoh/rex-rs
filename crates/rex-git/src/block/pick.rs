//! Chooses single lines or changes in the diff of a file.

use std::ops::RangeInclusive;

use super::{GitBlock, Target};
use crate::git::File;
use crate::patch::Patch;
use crate::work;

/// The choice of single lines in a file.
pub(super) struct Pick {
    patch: Patch,
    file: File,
    pub staged: bool,
    at: usize,
    by_line: bool,
    /// The other end of a selection of several lines.
    from: Option<usize>,
}

impl Pick {
    pub fn range(&self) -> RangeInclusive<usize> {
        if self.by_line {
            let from = self.from.unwrap_or(self.at);
            return from.min(self.at)..=from.max(self.at);
        }
        let mut blocks = self.patch.blocks().into_iter();
        blocks
            .find(|b| b.contains(&self.at))
            .unwrap_or(self.at..=self.at)
    }

    /// Goes to the next or previous change.
    pub fn step(&mut self, down: bool) {
        let blocks = self.patch.blocks();
        let mut places: Vec<_> = if self.by_line {
            let lines = blocks.into_iter().flatten();
            lines.filter(|i| self.patch.is_change(*i)).collect()
        } else {
            blocks.iter().map(|b| *b.start()).collect()
        };
        if !down {
            places.reverse();
        }
        let start = *self.range().start();
        let after = |place: &&usize| match (self.by_line, down) {
            (true, true) => **place > self.at,
            (true, false) => **place < self.at,
            (false, true) => **place > start,
            (false, false) => **place < start,
        };
        self.at = places.iter().find(after).copied().unwrap_or(self.at);
    }
}

impl GitBlock {
    /// Starts to choose lines, at this one if there is one.
    pub(super) fn choose(&mut self, line: Option<usize>) {
        let (Some(patch), Target::File { file, staged }) = (&self.patch, &self.target) else {
            return;
        };
        self.pick = Some(Pick {
            patch: patch.clone(),
            file: file.clone(),
            staged: *staged,
            at: 0,
            by_line: false,
            from: None,
        });
        self.pick_near(line.unwrap_or(0));
        self.hint();
    }

    /// Goes on with the choice after the file has changed.
    pub(super) fn pick_again(&mut self) {
        let Some(pick) = &mut self.pick else {
            return;
        };
        match (&self.patch, &self.target) {
            (Some(patch), Target::File { file, .. }) => {
                pick.patch.clone_from(patch);
                pick.file.clone_from(file);
                pick.from = None;
                let at = pick.at;
                self.pick_near(at);
            }
            _ => {
                self.pick = None;
                self.ui.leave_view();
            }
        }
    }

    /// Chooses the change at this line or the next one after it.
    pub(super) fn pick_near(&mut self, line: usize) {
        if let Some(pick) = &mut self.pick {
            let blocks = pick.patch.blocks();
            let next = blocks.iter().find(|b| *b.end() >= line);
            if let Some(block) = next.or(blocks.last()) {
                pick.at = if pick.by_line && block.contains(&line) {
                    line
                } else {
                    *block.start()
                };
            }
        }
        self.mark();
    }

    pub(super) fn mark(&mut self) {
        self.ui.view.marked = self.pick.as_ref().map(Pick::range);
    }

    pub(super) fn pick_key(&mut self, name: &str) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        match name {
            "arrow_up" | "k" => pick.step(false),
            "arrow_down" | "j" => pick.step(true),
            "a" => {
                pick.by_line = !pick.by_line;
                pick.from = None;
            }
            "v" => {
                pick.by_line = true;
                pick.from = match pick.from {
                    Some(_) => None,
                    None => Some(pick.at),
                };
            }
            "escape" if pick.from.is_some() => pick.from = None,
            "space" | "enter" => {
                let staged = pick.staged;
                if let Some(patch) = pick.patch.select(&pick.range(), staged) {
                    self.run(work::apply(patch, staged));
                }
            }
            "d" if !pick.staged => {
                if let Some(patch) = pick.patch.select(&pick.range(), true) {
                    self.ask(work::discard_part(patch));
                }
            }
            "d" => self.ui.complain("Unstage it first, and then discard it."),
            _ => return false,
        }
        self.mark();
        true
    }
}
