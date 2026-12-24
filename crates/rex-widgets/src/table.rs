use std::cell::{Cell as Shared, RefCell};
use std::ops::Range;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Modifier, Style};
use rex_block::ratatui::text::Span;
use rex_block::{Click, Key, Mouse};

use crate::{Action, WHEEL, scroll};

/// Longer cells are cut off.
const WIDEST: u16 = 40;
const GAP: u16 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// Align to the right, for numbers.
    pub right: bool,
    /// Shown after the name, for example an arrow that shows the sort order.
    pub mark: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell<'a> {
    Text(&'a str),
    /// The cell has no value.
    Null,
    /// The value is not known yet.
    Loading,
}

/// A table with one row of headings. It keeps no data and asks for the visible cells
/// when it is drawn.
#[derive(Default)]
pub struct Table {
    pub columns: Vec<Column>,
    /// The widest cell seen in each column so far. Widths never shrink, so that columns
    /// do not jump while scrolling.
    widths: RefCell<Vec<u16>>,
    count: usize,
    row: usize,
    column: usize,
    clicked: Option<(usize, usize)>,
    top: Shared<usize>,
    left: Shared<usize>,
    /// Where the table was drawn last, and the position of each visible column.
    area: Shared<Rect>,
    places: RefCell<Vec<(usize, Range<u16>)>>,
}

impl Table {
    pub fn new(columns: Vec<Column>) -> Self {
        Self {
            columns,
            ..Self::default()
        }
    }

    /// Sets the number of rows.
    pub fn set_count(&mut self, count: usize) {
        self.count = count;
        self.row = self.row.min(count.saturating_sub(1));
        self.clicked = None;
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// The selected row and column.
    pub fn selected(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    pub fn select(&mut self, row: usize, column: usize) {
        self.row = row.min(self.count.saturating_sub(1));
        self.column = column.min(self.columns.len().saturating_sub(1));
        self.clicked = None;
    }

    fn rows(&self) -> usize {
        self.area.get().height.saturating_sub(1).into()
    }

    /// The rows that the next drawing shows, assuming the size does not change.
    pub fn visible(&self) -> Range<usize> {
        let top = scroll(self.top.get(), self.row, self.rows(), self.count);
        top..(top + self.rows()).min(self.count)
    }

    pub fn key(&mut self, key: &Key) -> Action {
        if !key.is_down() {
            return Action::None;
        }
        let page = self.rows().max(2) - 1;
        let (row, column) = (self.row, self.column);
        let (row, column) = match key.name().as_str() {
            "arrow_up" => (row.saturating_sub(1), column),
            "arrow_down" => (row + 1, column),
            "page_up" => (row.saturating_sub(page), column),
            "page_down" => (row + page, column),
            "home" => (0, column),
            "end" => (usize::MAX, column),
            "arrow_left" => (row, column.saturating_sub(1)),
            "arrow_right" => (row, column + 1),
            "enter" if key.action == "press" && self.count > 0 => return Action::Open,
            _ => return Action::None,
        };
        let before = self.selected();
        self.select(row, column);
        if self.selected() == before {
            Action::None
        } else {
            Action::Changed
        }
    }

    pub fn mouse(&mut self, mouse: Mouse) -> Action {
        let area = self.area.get();
        let (top, rows) = (self.top.get(), self.rows());
        match mouse.what {
            Click::Left => {
                let places = self.places.get_mut();
                let column = places.iter().find(|p| p.1.contains(&mouse.column));
                let column = column.map(|p| p.0);
                let row = usize::from(mouse.row).checked_sub(area.y.into());
                match (row, column) {
                    (Some(0), Some(column)) => {
                        self.select(self.row, column);
                        Action::Heading(column)
                    }
                    (Some(row), column) if row > 0 && row <= rows && top + row <= self.count => {
                        let at = (top + row - 1, column.unwrap_or(self.column));
                        let again = self.clicked == Some(at);
                        self.select(at.0, at.1);
                        if again {
                            return Action::Open;
                        }
                        self.clicked = Some(at);
                        Action::Changed
                    }
                    _ => Action::None,
                }
            }
            Click::WheelUp | Click::WheelDown => {
                let top = match mouse.what {
                    Click::WheelUp => top.saturating_sub(WHEEL),
                    _ => (top + WHEEL).min(self.count.saturating_sub(rows)),
                };
                self.top.set(top);
                let last = (top + rows).min(self.count).max(1) - 1;
                self.select(self.row.clamp(top.min(last), last), self.column);
                Action::Changed
            }
            _ => Action::None,
        }
    }

    /// Draws the headings and the visible rows. `cell` returns the value at a row and
    /// column.
    pub fn draw<'a>(
        &self,
        buffer: &mut Buffer,
        area: Rect,
        cell: impl Fn(usize, usize) -> Cell<'a>,
    ) {
        let area = area.intersection(buffer.area);
        self.area.set(area);
        let mut places = self.places.borrow_mut();
        places.clear();
        if area.is_empty() {
            return;
        }
        let visible = self.visible();
        self.top.set(visible.start);

        let mut widths = self.widths.borrow_mut();
        widths.resize(self.columns.len(), 1);
        for (i, column) in self.columns.iter().enumerate() {
            let head = width(&column.name) + width(column.mark);
            let cells = visible.clone().map(|row| match cell(row, i) {
                Cell::Text(text) => width(text),
                _ => 1,
            });
            let widest = cells.max().unwrap_or(1).max(head).max(widths[i]);
            widths[i] = widest.min(WIDEST);
        }

        let dim = Style::new().add_modifier(Modifier::DIM);
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let selected = Style::new().add_modifier(Modifier::REVERSED);
        let numbers = width(&self.count.to_string());
        for (y, row) in (area.y + 1..).zip(visible.clone()) {
            let number = format!("{:>1$}", row + 1, usize::from(numbers));
            buffer.set_stringn(area.x + 1, y, number, room(area, area.x + 1), dim);
        }

        let first = area.x + 1 + numbers + GAP;
        let end = area.right();
        let left = self.first_column(&widths, end.saturating_sub(first));
        self.left.set(left);
        let mut x = first;
        for (i, column) in self.columns.iter().enumerate().skip(left) {
            if x >= end {
                break;
            }
            let wide = widths[i].min(end - x);
            // The gap belongs to the column, so that every click hits one.
            places.push((i, x..(x + wide + GAP).min(end)));
            let head = format!("{}{}", column.name, column.mark);
            let style = if i == self.column {
                bold.add_modifier(Modifier::UNDERLINED)
            } else {
                bold
            };
            put(buffer, x, area.y, wide, &head, column.right, style);
            for (y, row) in (area.y + 1..).zip(visible.clone()) {
                let (text, style) = match cell(row, i) {
                    Cell::Text(text) => (text, Style::new()),
                    Cell::Null => ("-", dim),
                    Cell::Loading => ("", dim),
                };
                put(buffer, x, y, wide, text, column.right, style);
                if row == self.row {
                    let style = if i == self.column { selected } else { bold };
                    buffer.set_style(Rect::new(x, y, wide, 1), style);
                }
            }
            x = x.saturating_add(wide + GAP);
        }
    }

    /// The first column to show so that the selected one fits.
    fn first_column(&self, widths: &[u16], room: u16) -> usize {
        let mut left = self.left.get().min(self.column);
        let fits = |left: usize| {
            let all = widths.get(left..=self.column).unwrap_or_default();
            let gaps = all.len().saturating_sub(1) * usize::from(GAP);
            all.iter().map(|w| usize::from(*w)).sum::<usize>() + gaps <= room.into()
        };
        while left < self.column && !fits(left) {
            left += 1;
        }
        left
    }
}

fn width(text: &str) -> u16 {
    // Text far wider than any column does not have to be measured exactly.
    let text = text.get(..400).unwrap_or(text);
    Span::raw(text).width().min(1000) as u16
}

fn room(area: Rect, x: u16) -> usize {
    area.right().saturating_sub(x).into()
}

fn put(buffer: &mut Buffer, x: u16, y: u16, wide: u16, text: &str, right: bool, style: Style) {
    let long = width(text);
    if long > wide {
        buffer.set_stringn(x, y, text, usize::from(wide.saturating_sub(1)), style);
        if wide > 0 {
            buffer.set_string(x + wide - 1, y, "…", style);
        }
        return;
    }
    let x = if right { x + wide - long } else { x };
    buffer.set_stringn(x, y, text, wide.into(), style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::tests::{click, key, text};

    fn table() -> Table {
        let column = |name: &str, right| Column {
            name: name.into(),
            right,
            mark: "",
        };
        let mut table = Table::new(vec![
            column("id", true),
            column("name", false),
            column("note", false),
        ]);
        table.set_count(1000);
        table
    }

    fn drawn(table: &Table, width: u16) -> Vec<String> {
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, 6));
        table.draw(&mut buffer, Rect::new(0, 1, width, 5), |row, column| {
            assert!(row < table.count());
            match (row, column) {
                (_, 0) => Cell::Text(["7", "42"][row % 2]),
                (_, 1) => Cell::Text("Ada"),
                (1, 2) => Cell::Null,
                (2, 2) => Cell::Loading,
                _ => Cell::Text("a remark that is much longer than any column may be"),
            }
        });
        text(&buffer)
    }

    #[test]
    fn draws_aligned_columns() {
        let mut table = table();
        table.columns[0].mark = " ↓";
        assert_eq!(
            drawn(&table, 70),
            [
                "",
                "       id ↓  name  note",
                "    1     7  Ada   a remark that is much longer than any c…",
                "    2    42  Ada   -",
                "    3     7  Ada",
                "    4    42  Ada   a remark that is much longer than any c…",
            ]
        );
    }

    #[test]
    fn only_the_visible_rows_are_needed() {
        let mut table = table();
        drawn(&table, 30);
        assert_eq!(table.visible(), 0..4);
        table.key(&key("end"));
        assert_eq!(table.visible(), 996..1000);
        table.key(&key("page_up"));
        assert_eq!(table.selected().0, 996);
        table.set_count(3);
        assert_eq!(table.visible(), 0..3);
        assert_eq!(table.selected().0, 2);
        table.set_count(0);
        assert_eq!(table.key(&key("enter")), Action::None);
        drawn(&table, 30);
    }

    #[test]
    fn scrolls_sideways_to_the_selected_column() {
        let mut table = table();
        assert!(drawn(&table, 24)[1].contains("name"));
        table.key(&key("arrow_right"));
        table.key(&key("arrow_right"));
        assert_eq!(table.key(&key("arrow_right")), Action::None);
        let rows = drawn(&table, 24);
        assert!(rows[1].contains("note") && !rows[1].contains("name"));
        for _ in 0..2 {
            table.key(&key("arrow_left"));
        }
        assert!(drawn(&table, 24)[1].contains("id"));
    }

    #[test]
    fn the_mouse_selects_opens_and_picks_headings() {
        let mut table = table();
        drawn(&table, 70);
        // "Ada" in the third row.
        assert_eq!(table.mouse(click(Click::Left, 12, 4)), Action::Changed);
        assert_eq!(table.selected(), (2, 1));
        assert_eq!(table.mouse(click(Click::Left, 12, 4)), Action::Open);
        assert_eq!(table.mouse(click(Click::Left, 12, 1)), Action::Heading(1));
        assert_eq!(table.mouse(click(Click::Left, 12, 0)), Action::None);
        table.mouse(click(Click::WheelDown, 12, 3));
        assert_eq!(table.visible(), 3..7);
        assert_eq!(table.selected().0, 3);
    }

    #[test]
    fn tiny_panes_do_not_panic() {
        let table = table();
        for width in 0..12 {
            drawn(&table, width);
        }
        table.draw(&mut Buffer::empty(Rect::ZERO), Rect::ZERO, |_, _| {
            Cell::Null
        });
    }
}
