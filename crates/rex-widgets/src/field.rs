use rex_block::Key;

/// A one-line text input. The cursor is always at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub text: String,
}

impl Field {
    /// Returns whether the text changed.
    pub fn key(&mut self, key: &Key) -> bool {
        if !key.is_down() {
            return false;
        }
        match key.name().as_str() {
            "backspace" => self.text.pop().is_some(),
            "ctrl+key_u" => !std::mem::take(&mut self.text).is_empty(),
            "space" => {
                self.text.push(' ');
                true
            }
            name if name.chars().count() == 1 => {
                self.text.push_str(name);
                true
            }
            _ => false,
        }
    }

    /// Adds pasted text. Line breaks become spaces.
    pub fn paste(&mut self, text: &str) {
        let text = text.trim_end_matches(['\r', '\n']).replace("\r\n", " ");
        self.text
            .extend(text.chars().map(|c| if c.is_control() { ' ' } else { c }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::tests::key;

    #[test]
    fn takes_text_and_nothing_else() {
        let mut field = Field::default();
        for name in ["a", "space", "å"] {
            assert!(field.key(&key(name)));
        }
        for name in ["enter", "arrow_up", "tab"] {
            assert!(!field.key(&key(name)));
        }
        assert_eq!(field.text, "a å");
        assert!(field.key(&key("backspace")));
        field.paste("b\r\nc\n");
        assert_eq!(field.text, "a b c");
    }
}
