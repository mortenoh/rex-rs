use rex_block::Key;

/// A text input with a cursor, for one line or for several.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    text: Vec<char>,
    at: usize,
    /// Whether the text may have several lines.
    lines: bool,
}

impl Editor {
    pub fn new(text: &str, lines: bool) -> Self {
        let text: Vec<_> = text.chars().collect();
        Self {
            at: text.len(),
            text,
            lines,
        }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// Whether the text may have several lines.
    pub fn has_lines(&self) -> bool {
        self.lines
    }

    /// The line and the column of the cursor, counted in characters.
    pub fn cursor(&self) -> (usize, usize) {
        let before = &self.text[..self.at];
        let line = before.iter().filter(|c| **c == '\n').count();
        (line, self.at - self.start(self.at))
    }

    /// Where the line that contains this place starts.
    fn start(&self, at: usize) -> usize {
        let before = self.text[..at].iter().rposition(|c| *c == '\n');
        before.map_or(0, |i| i + 1)
    }

    fn end(&self, at: usize) -> usize {
        let after = self.text[at..].iter().position(|c| *c == '\n');
        after.map_or(self.text.len(), |i| at + i)
    }

    /// Where the word before the cursor starts.
    fn word(&self) -> usize {
        let mut at = self.at;
        while at > 0 && self.text[at - 1].is_whitespace() {
            at -= 1;
        }
        while at > 0 && !self.text[at - 1].is_whitespace() {
            at -= 1;
        }
        at
    }

    fn insert(&mut self, c: char) {
        self.text.insert(self.at, c);
        self.at += 1;
    }

    fn remove(&mut self, from: usize) {
        self.text.drain(from..self.at);
        self.at = from;
    }

    fn vertical(&mut self, down: bool) {
        let start = self.start(self.at);
        let column = self.at - start;
        let line = if down {
            let end = self.end(self.at);
            (end < self.text.len()).then_some(end + 1)
        } else {
            (start > 0).then(|| self.start(start - 1))
        };
        if let Some(line) = line {
            self.at = (line + column).min(self.end(line));
        }
    }

    /// Returns whether the editor uses this key.
    pub fn key(&mut self, key: &Key) -> bool {
        if !key.is_down() {
            return false;
        }
        match key.name().as_str() {
            "backspace" => self.remove(self.at.saturating_sub(1)),
            "delete" if self.at < self.text.len() => {
                self.text.remove(self.at);
            }
            "delete" => {}
            "ctrl+key_w" | "alt+backspace" => self.remove(self.word()),
            "ctrl+key_u" => self.remove(self.start(self.at)),
            "ctrl+key_k" => {
                let end = self.end(self.at);
                self.text.drain(self.at..end);
            }
            "arrow_left" => self.at = self.at.saturating_sub(1),
            "arrow_right" => self.at = (self.at + 1).min(self.text.len()),
            "alt+arrow_left" => self.at = self.word(),
            "arrow_up" => self.vertical(false),
            "arrow_down" => self.vertical(true),
            "home" | "ctrl+key_a" => self.at = self.start(self.at),
            "end" | "ctrl+key_e" => self.at = self.end(self.at),
            "alt+enter" | "shift+enter" | "ctrl+key_j" if self.lines => self.insert('\n'),
            "space" => self.insert(' '),
            name => {
                let mut chars = name.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else {
                    return false;
                };
                self.insert(c);
            }
        }
        true
    }

    pub fn paste(&mut self, text: &str) {
        let text = text.trim_end_matches(['\r', '\n']).replace("\r\n", "\n");
        for c in text.chars() {
            match c {
                '\n' if self.lines => self.insert('\n'),
                c if c.is_control() => self.insert(' '),
                c => self.insert(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::tests::key;

    fn press(editor: &mut Editor, names: &[&str]) {
        for name in names {
            assert!(editor.key(&key(name)), "{name}");
        }
    }

    #[test]
    fn edits_in_the_middle_of_a_line() {
        let mut editor = Editor::new("fix te bug", false);
        press(&mut editor, &["arrow_left"; 5]);
        press(&mut editor, &["h"]);
        assert_eq!(editor.text(), "fix the bug");
        press(&mut editor, &["ctrl+key_w", "ctrl+key_w", "end", "s"]);
        assert_eq!(editor.text(), "e bugs");
        press(&mut editor, &["home", "delete", "space", "ctrl+key_k"]);
        assert_eq!(editor.text(), " ");
        assert!(!editor.key(&key("enter")) && !editor.key(&key("escape")));
        editor.paste("a\nb\n");
        assert_eq!(editor.text(), " a b");
    }

    #[test]
    fn moves_between_lines() {
        let mut editor = Editor::new("", true);
        editor.paste("title\r\n\r\nlonger text");
        assert_eq!(editor.cursor(), (2, 11));
        press(&mut editor, &["arrow_up"]);
        assert_eq!(editor.cursor(), (1, 0));
        press(&mut editor, &["arrow_up", "arrow_up", "end"]);
        assert_eq!(editor.cursor(), (0, 5));
        press(&mut editor, &["alt+enter", "x"]);
        assert_eq!(editor.text(), "title\nx\n\nlonger text");
        press(&mut editor, &["ctrl+key_u", "backspace"]);
        assert_eq!(editor.text(), "title\n\nlonger text");
        press(&mut editor, &["arrow_down", "arrow_down", "arrow_down"]);
        // The empty line in between has no other column.
        assert_eq!(editor.cursor(), (2, 0));
    }
}
