use std::cell::Cell;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Modifier, Style};
use rex_block::{Click, Key, Mouse};

use crate::{Action, Field, WHEEL, scroll};

/// A list that is searched by typing.
#[derive(Default)]
pub struct List {
    names: Vec<String>,
    search: Field,
    /// Indexes of the names that match the search.
    found: Vec<usize>,
    /// The selected position in `found`.
    at: usize,
    /// The position that was clicked last.
    clicked: Option<usize>,
    top: Cell<usize>,
    /// Where the list was drawn last, to locate mouse events.
    area: Cell<Rect>,
}

impl List {
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let mut list = Self::default();
        list.set_names(names);
        list
    }

    /// Replaces all names and keeps the search text.
    pub fn set_names(&mut self, names: impl IntoIterator<Item = String>) {
        self.names = names.into_iter().collect();
        self.find();
    }

    pub fn name(&self, index: usize) -> &str {
        &self.names[index]
    }

    /// The number of names, whether they match the search or not.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn search(&self) -> &str {
        &self.search.text
    }

    pub fn set_search(&mut self, text: &str) {
        self.search.text = text.into();
        self.find();
    }

    /// Indexes of the names that match the search text.
    pub fn found(&self) -> &[usize] {
        &self.found
    }

    /// Indexes of the names that contain every word of `text`. Names that start with
    /// the text come first.
    pub fn matches(&self, text: &str) -> Vec<usize> {
        let text = text.to_lowercase();
        let lower: Vec<_> = self.names.iter().map(|n| n.to_lowercase()).collect();
        let has = |i: &usize| text.split_whitespace().all(|w| lower[*i].contains(w));
        let mut found: Vec<_> = (0..lower.len()).filter(has).collect();
        found.sort_by_key(|i| !lower[*i].starts_with(text.trim()));
        found
    }

    fn find(&mut self) {
        self.found = self.matches(&self.search.text);
        self.at = 0;
        self.clicked = None;
    }

    /// The index of the selected name.
    pub fn selected(&self) -> Option<usize> {
        self.found.get(self.at).copied()
    }

    /// The index of the name that was last drawn on this row of the pane.
    pub fn at_row(&self, row: u16) -> Option<usize> {
        let area = self.area.get();
        let below = row.checked_sub(area.y).filter(|r| *r < area.height)?;
        self.found.get(self.top.get() + usize::from(below)).copied()
    }

    /// Selects a name by its index, unless the search hides it.
    pub fn select(&mut self, index: usize) {
        if let Some(at) = self.found.iter().position(|i| *i == index) {
            self.at = at;
            self.clicked = None;
        }
    }

    /// Moves the selection up or down, for keys and controllers.
    pub fn step(&mut self, by: isize) -> Action {
        let last = self.found.len().saturating_sub(1);
        let at = self.at.saturating_add_signed(by).min(last);
        self.clicked = None;
        if std::mem::replace(&mut self.at, at) == at {
            Action::None
        } else {
            Action::Changed
        }
    }

    pub fn key(&mut self, key: &Key) -> Action {
        if !key.is_down() {
            return Action::None;
        }
        let page = usize::from(self.area.get().height).max(2) as isize - 1;
        match key.name().as_str() {
            "arrow_up" => self.step(-1),
            "arrow_down" => self.step(1),
            "page_up" => self.step(-page),
            "page_down" => self.step(page),
            "home" => self.step(isize::MIN),
            "end" => self.step(isize::MAX),
            "enter" if key.action == "press" && self.selected().is_some() => Action::Open,
            "escape" if !self.search.text.is_empty() => {
                self.set_search("");
                Action::Changed
            }
            _ if self.search.key(key) => {
                self.find();
                Action::Changed
            }
            _ => Action::None,
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.search.paste(text);
        self.find();
    }

    /// The first click selects an entry and the second one opens it, because a single
    /// click may only be meant to focus the pane.
    pub fn mouse(&mut self, mouse: Mouse) -> Action {
        let area = self.area.get();
        let (top, rows) = (self.top.get(), usize::from(area.height));
        let count = self.found.len();
        match mouse.what {
            Click::Left => {
                let row = usize::from(mouse.row).checked_sub(area.y.into());
                let at = row.filter(|r| *r < rows).map(|r| top + r);
                let at = at.filter(|at| *at < count);
                let again = at.is_some() && at == self.clicked;
                self.clicked = at.filter(|_| !again);
                self.at = at.unwrap_or(self.at);
                if again { Action::Open } else { Action::Changed }
            }
            Click::WheelUp | Click::WheelDown => {
                let top = match mouse.what {
                    Click::WheelUp => top.saturating_sub(WHEEL),
                    _ => (top + WHEEL).min(count.saturating_sub(rows)),
                };
                self.top.set(top);
                let last = (top + rows).min(count).max(1) - 1;
                self.at = self.at.clamp(top.min(last), last);
                self.clicked = None;
                Action::Changed
            }
            _ => Action::None,
        }
    }

    /// Draws the matching names, one per row.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        let area = area.intersection(buffer.area);
        let rows = usize::from(area.height);
        let top = scroll(self.top.get(), self.at, rows, self.found.len());
        self.top.set(top);
        self.area.set(area);
        for (row, i) in self.found.iter().skip(top).take(rows).enumerate() {
            let style = if top + row == self.at {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            let text = format!(" {} ", self.names[*i]);
            let y = area.y + row as u16;
            buffer.set_stringn(area.x, y, text, area.width.into(), style);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn key(name: &str) -> Key {
        let text = if name.chars().count() == 1 { name } else { "" };
        Key {
            key: name.into(),
            text: text.into(),
            action: "press".into(),
            ..Key::default()
        }
    }

    pub fn click(what: Click, column: u16, row: u16) -> Mouse {
        Mouse { what, column, row }
    }

    pub fn text(buffer: &Buffer) -> Vec<String> {
        let rows = buffer.content.chunks(usize::from(buffer.area.width).max(1));
        rows.map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
            .map(|r| r.trim_end().to_owned())
            .collect()
    }

    fn list() -> List {
        List::new((0..100).map(|i| format!("Entry {i}")))
    }

    fn drawn(list: &List) -> Vec<String> {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 12));
        list.draw(&mut buffer, Rect::new(0, 2, 20, 10));
        text(&buffer)
    }

    #[test]
    fn searches_for_every_word() {
        let mut list = List::new(["Super Mario", "Mario Kart", "Zelda"].map(String::from));
        for c in ["m", "a", "R"] {
            assert_eq!(list.key(&key(c)), Action::Changed);
        }
        assert_eq!(list.found(), [1, 0]);
        list.set_search("mario su");
        assert_eq!(list.found(), [0]);
        assert_eq!(list.selected(), Some(0));
        list.set_search("nothing");
        assert_eq!(list.selected(), None);
        assert_eq!(list.key(&key("enter")), Action::None);
        assert_eq!(list.key(&key("escape")), Action::Changed);
        assert_eq!(list.found().len(), 3);
        assert_eq!(list.key(&key("escape")), Action::None);
    }

    #[test]
    fn moves_with_keys_and_stays_visible() {
        let mut list = list();
        assert_eq!(list.key(&key("arrow_up")), Action::None);
        assert_eq!(drawn(&list)[2], " Entry 0");
        list.key(&key("page_down"));
        assert_eq!(list.selected(), Some(9));
        assert_eq!(drawn(&list)[2], " Entry 0");
        list.key(&key("arrow_down"));
        assert_eq!(drawn(&list)[2], " Entry 1");
        list.key(&key("end"));
        assert_eq!(drawn(&list)[11], " Entry 99");
        list.key(&key("home"));
        assert_eq!(drawn(&list)[2], " Entry 0");
        list.select(50);
        assert_eq!(list.selected(), Some(50));
    }

    #[test]
    fn the_second_click_opens() {
        let mut list = list();
        drawn(&list);
        assert_eq!(list.mouse(click(Click::Left, 3, 5)), Action::Changed);
        assert_eq!(list.selected(), Some(3));
        assert_eq!(list.mouse(click(Click::Left, 3, 6)), Action::Changed);
        assert_eq!(list.mouse(click(Click::Left, 3, 6)), Action::Open);
        // Clicks outside the list select nothing.
        list.mouse(click(Click::Left, 3, 0));
        assert_eq!(list.mouse(click(Click::Left, 3, 0)), Action::Changed);
        assert_eq!(list.selected(), Some(4));
    }

    #[test]
    fn the_wheel_scrolls_and_the_selection_follows() {
        let mut list = list();
        drawn(&list);
        list.mouse(click(Click::WheelDown, 0, 5));
        assert_eq!(drawn(&list)[2], " Entry 3");
        assert_eq!(list.selected(), Some(3));
        list.mouse(click(Click::Left, 0, 2));
        assert_eq!(list.selected(), Some(3));
        list.mouse(click(Click::WheelUp, 0, 5));
        assert_eq!(drawn(&list)[2], " Entry 0");
    }

    #[test]
    fn an_empty_list_does_nothing() {
        let mut list = List::default();
        drawn(&list);
        for what in [Click::Left, Click::WheelDown, Click::WheelUp] {
            list.mouse(click(what, 0, 3));
        }
        for name in ["end", "page_up", "enter"] {
            assert_eq!(list.key(&key(name)), Action::None);
        }
        list.draw(&mut Buffer::empty(Rect::ZERO), Rect::ZERO);
    }
}
