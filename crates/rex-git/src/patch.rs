//! Takes single lines out of a diff, to stage only a part of a file.

use std::ops::RangeInclusive;

/// The diff of a single file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    lines: Vec<String>,
    /// The indexes of the lines that start with `@@`.
    hunks: Vec<usize>,
}

/// The numbers of the first lines in a hunk header, and what follows it.
fn header(line: &str) -> Option<(u32, u32, &str)> {
    let (ranges, rest) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let first = |range: &str| range.split(',').next()?.parse().ok();
    Some((first(old)?, first(new)?, rest))
}

impl Patch {
    /// Returns nothing if there is no text to choose from, as with a binary file.
    pub fn parse(diff: &str) -> Option<Self> {
        let lines: Vec<_> = diff.split_terminator('\n').map(String::from).collect();
        let mut hunks = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if header(line).is_some() {
                hunks.push(i);
            }
        }
        // Characters that could not be read would be written back changed.
        let ok = !hunks.is_empty() && !diff.contains('\u{fffd}');
        ok.then_some(Self { lines, hunks })
    }

    pub fn is_change(&self, line: usize) -> bool {
        self.hunks.first().is_some_and(|h| line > *h)
            && self
                .lines
                .get(line)
                .is_some_and(|l| l.starts_with(['+', '-']))
    }

    /// The groups of changed lines that follow each other.
    pub fn blocks(&self) -> Vec<RangeInclusive<usize>> {
        let mut blocks: Vec<RangeInclusive<usize>> = Vec::new();
        for i in (0..self.lines.len()).filter(|i| self.is_change(*i)) {
            match blocks.last_mut() {
                // A remark about a missing newline does not end a group.
                Some(last)
                    if (last.end() + 1..i).all(|between| self.lines[between].starts_with('\\')) =>
                {
                    *last = *last.start()..=i;
                }
                _ => blocks.push(i..=i),
            }
        }
        blocks
    }

    /// A patch with only the changes in these lines. With `reverse`, it is meant for
    /// `git apply --reverse`, which takes the changes back.
    pub fn select(&self, wanted: &RangeInclusive<usize>, reverse: bool) -> Option<String> {
        let mut body = String::new();
        let mut all = true;
        // The changes that are left out keep their lines as they are now.
        let (dropped, kept) = if reverse { ('-', '+') } else { ('+', '-') };
        for (n, start) in self.hunks.iter().enumerate() {
            let end = self.hunks.get(n + 1).copied().unwrap_or(self.lines.len());
            let (old, new, rest) = header(&self.lines[*start])?;
            let (mut before, mut after) = (0, 0);
            let (mut text, mut changes, mut skipped) = (String::new(), false, false);
            for (i, line) in self.lines.iter().enumerate().take(end).skip(start + 1) {
                let sign = line.chars().next().unwrap_or(' ');
                if sign == '\\' {
                    if !skipped {
                        text += line;
                        text.push('\n');
                    }
                    continue;
                }
                skipped = false;
                let sign = if !matches!(sign, '+' | '-') || wanted.contains(&i) {
                    changes |= matches!(sign, '+' | '-');
                    sign
                } else {
                    all = false;
                    if sign == dropped {
                        skipped = true;
                        continue;
                    }
                    debug_assert_eq!(sign, kept);
                    ' '
                };
                before += u32::from(sign != '+');
                after += u32::from(sign != '-');
                text.push(sign);
                text += line.get(1..).unwrap_or_default();
                text.push('\n');
            }
            if changes {
                body += &format!("@@ -{old},{before} +{new},{after} @@{rest}\n{text}");
            }
        }
        if body.is_empty() {
            return None;
        }
        Some(self.top(all) + &body)
    }

    /// The lines above the hunks. A part of a new or deleted file only changes it.
    fn top(&self, all: bool) -> String {
        let lines = &self.lines[..self.hunks[0]];
        let name = |sign: &str| lines.iter().find_map(|l| l.strip_prefix(sign));
        let (old, new) = (name("--- "), name("+++ "));
        let null = "/dev/null";
        let is_partial = !all && (old == Some(null) || new == Some(null));
        let mut top = String::new();
        for line in lines {
            let line = match (is_partial, line.as_str()) {
                (true, l) if l.starts_with("new file") || l.starts_with("deleted file") => continue,
                (true, l) if l.starts_with("index ") => continue,
                (true, "--- /dev/null") => {
                    format!("--- a/{}", new.unwrap_or_default().trim_start_matches("b/"))
                }
                (true, "+++ /dev/null") => {
                    format!("+++ b/{}", old.unwrap_or_default().trim_start_matches("a/"))
                }
                (_, l) => l.to_owned(),
            };
            top += &line;
            top.push('\n');
        }
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n\
        @@ -1,4 +1,5 @@ fn main\n one\n-two\n+TWO\n+more\n three\n four\n\
        @@ -9,2 +10,3 @@\n nine\n+new\n ten\n";

    #[test]
    fn groups_the_changes() {
        let patch = Patch::parse(DIFF).unwrap();
        assert_eq!(patch.blocks(), [6..=8, 13..=13]);
        // The names of the files are no changes.
        assert!(!patch.is_change(2) && !patch.is_change(3));
        assert_eq!(Patch::parse("Binary files a and b differ\n"), None);
    }

    #[test]
    fn selects_whole_groups_and_single_lines() {
        let patch = Patch::parse(DIFF).unwrap();
        let second = patch.select(&(13..=13), false).unwrap();
        assert!(second.ends_with("+++ b/f\n@@ -9,2 +10,3 @@\n nine\n+new\n ten\n"));
        // Adding one line leaves the old one alone.
        let line = patch.select(&(8..=8), false).unwrap();
        assert!(line.ends_with("@@ -1,4 +1,5 @@ fn main\n one\n two\n+more\n three\n four\n"));
        // Taking one line back leaves the other new ones in place.
        let back = patch.select(&(8..=8), true).unwrap();
        assert!(back.ends_with("@@ -1,4 +1,5 @@ fn main\n one\n TWO\n+more\n three\n four\n"));
        assert_eq!(patch.select(&(5..=5), false), None);
    }

    #[test]
    fn a_part_of_a_new_file_is_a_change_to_it() {
        let diff = "diff --git a/n b/n\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/n\n\
            @@ -0,0 +1,2 @@\n+a\n+b\n\\ No newline at end of file\n";
        let patch = Patch::parse(diff).unwrap();
        assert_eq!(patch.blocks().first(), Some(&(6..=7)));
        assert_eq!(patch.select(&(6..=7), true).unwrap(), diff);
        let part = patch.select(&(7..=7), true).unwrap();
        assert!(
            part.contains("--- a/n\n+++ b/n\n@@ -0,1 +1,2 @@\n a\n+b\n\\ No newline"),
            "{part}"
        );
        assert!(!part.contains("new file"));
    }
}
