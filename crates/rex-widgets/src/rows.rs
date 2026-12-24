use std::cell::Cell;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};
use rex_block::{Click, Mouse};

use crate::{Action, WHEEL, scroll};

/// Colored rows to select from. Unlike [`List`](crate::List), it leaves typing to the
/// block, so that letters can be used as commands.
#[derive(Default)]
pub struct Rows {
    rows: Vec<Line<'static>>,
    /// The rows that contain the search text.
    found: Vec<usize>,
    search: String,
    at: usize,
    clicked: Option<usize>,
    top: Cell<usize>,
    area: Cell<Rect>,
}

fn text(line: &Line) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

impl Rows {
    /// Replaces the rows. The same position stays selected.
    pub fn set(&mut self, rows: Vec<Line<'static>>) {
        self.rows = rows;
        self.find();
    }

    fn find(&mut self) {
        let search = self.search.to_lowercase();
        let words: Vec<_> = search.split_whitespace().collect();
        let has = |row: &Line| {
            let row = text(row).to_lowercase();
            words.iter().all(|w| row.contains(*w))
        };
        self.found = (0..self.rows.len())
            .filter(|i| words.is_empty() || has(&self.rows[*i]))
            .collect();
        self.at = self.at.min(self.found.len().saturating_sub(1));
        self.clicked = None;
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    /// Shows only the rows that contain every word of this text.
    pub fn set_search(&mut self, text: &str) {
        let selected = self.selected();
        self.search = text.into();
        self.find();
        self.at = 0;
        if let Some(i) = selected {
            self.select(i);
        }
    }

    /// The index of the selected row.
    pub fn selected(&self) -> Option<usize> {
        self.found.get(self.at).copied()
    }

    /// The selected row.
    pub fn row(&self) -> Option<&Line<'static>> {
        self.rows.get(self.selected()?)
    }

    /// Selects a row by its index, unless the search hides it.
    pub fn select(&mut self, index: usize) {
        if let Some(at) = self.found.iter().position(|i| *i == index) {
            self.at = at;
            self.clicked = None;
        }
    }

    /// Moves the selection up or down.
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

    /// The number of rows that a page has.
    pub fn page(&self) -> isize {
        self.area.get().height.max(2) as isize - 1
    }

    /// A click selects a row, and a click on the row that was clicked last opens it.
    pub fn mouse(&mut self, mouse: Mouse) -> Action {
        let area = self.area.get();
        let (top, rows) = (self.top.get(), usize::from(area.height));
        let count = self.found.len();
        match mouse.what {
            Click::Left => {
                let row = usize::from(mouse.row).checked_sub(area.y.into());
                let at = row.filter(|r| *r < rows).map(|r| top + r);
                let Some(at) = at.filter(|at| *at < count) else {
                    self.clicked = None;
                    return Action::None;
                };
                let again = self.clicked == Some(at);
                self.clicked = (!again).then_some(at);
                self.at = at;
                if again { Action::Open } else { Action::Changed }
            }
            Click::WheelUp | Click::WheelDown => {
                let new = match mouse.what {
                    Click::WheelUp => top.saturating_sub(WHEEL),
                    _ => (top + WHEEL).min(count.saturating_sub(rows)),
                };
                self.top.set(new);
                let last = (new + rows).min(count).max(1) - 1;
                let at = self.at.clamp(new.min(last), last);
                self.clicked = None;
                if std::mem::replace(&mut self.at, at) == at && new == top {
                    Action::None
                } else {
                    Action::Changed
                }
            }
            _ => Action::None,
        }
    }

    /// Where the selected row is, such as `3 of 12`.
    pub fn place(&self) -> String {
        match self.found.len() {
            0 => String::new(),
            n => format!("{} of {n}", self.at + 1),
        }
    }

    /// Draws the rows. The selected one is highlighted if the widget is `active`.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect, active: bool) {
        let area = area.intersection(buffer.area);
        let rows = usize::from(area.height);
        let top = scroll(self.top.get(), self.at, rows, self.found.len());
        self.top.set(top);
        self.area.set(area);
        for (row, i) in self.found.iter().skip(top).take(rows).enumerate() {
            let y = area.y + row as u16;
            let line = &self.rows[*i];
            if top + row != self.at {
                buffer.set_line(area.x, y, line, area.width);
            } else if active {
                // The text gets the color of the background, which any theme keeps readable.
                let style = Style::new().fg(Color::Blue).reversed().bold();
                let rest = usize::from(area.width).saturating_sub(line.width());
                let text = format!("{}{}", text(line), " ".repeat(rest));
                buffer.set_line(area.x, y, &Span::styled(text, style).into(), area.width);
            } else {
                buffer.set_line(area.x, y, line, area.width);
                let row = Rect::new(area.x, y, area.width, 1);
                buffer.set_style(row, Style::new().bold());
            }
        }
    }
}
