use std::cell::Cell;
use std::ops::RangeInclusive;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Style;
use rex_block::ratatui::text::Line;

/// A long text that can be scrolled.
#[derive(Default)]
pub struct View {
    pub title: String,
    lines: Vec<Line<'static>>,
    top: Cell<usize>,
    left: usize,
    /// Stay at the end while lines are added, until the user scrolls up.
    follow: Cell<bool>,
    /// Lines that are highlighted and kept in sight.
    pub marked: Option<RangeInclusive<usize>>,
    area: Cell<Rect>,
}

impl View {
    /// Shows another text from its start.
    pub fn show(&mut self, title: impl Into<String>, lines: Vec<Line<'static>>) {
        *self = Self {
            title: title.into(),
            lines,
            area: self.area.clone(),
            ..Self::default()
        };
    }

    /// Replaces the text and stays at the same place.
    pub fn update(&mut self, lines: Vec<Line<'static>>) {
        self.lines = lines;
    }

    /// Adds lines at the end, and drops the first ones if there are more than `keep`.
    pub fn add(&mut self, lines: impl IntoIterator<Item = Line<'static>>, keep: usize) {
        self.lines.extend(lines);
        let extra = self.lines.len().saturating_sub(keep);
        self.lines.drain(..extra);
        self.top.set(self.top.get().saturating_sub(extra));
    }

    /// Goes to the end and stays there while lines are added.
    pub fn follow(&mut self) {
        self.follow.set(true);
    }

    pub fn is_following(&self) -> bool {
        self.follow.get()
    }

    pub fn lines(&self) -> &[Line<'static>] {
        &self.lines
    }

    fn last_top(&self) -> usize {
        let rows = usize::from(self.area.get().height);
        self.lines.len().saturating_sub(rows)
    }

    /// Scrolls up or down. Returns whether anything moved.
    pub fn scroll(&mut self, by: isize) -> bool {
        let last = self.last_top();
        let old = if self.follow.get() {
            last
        } else {
            self.top.get().min(last)
        };
        let new = old.saturating_add_signed(by).min(last);
        self.top.set(new);
        if by < 0 {
            self.follow.set(false);
        } else if new == last && self.lines.len() > usize::from(self.area.get().height) {
            // Only a text that grows makes a difference here.
            self.follow.set(self.follow.get() || new != old);
        }
        new != old
    }

    pub fn shift(&mut self, by: isize) {
        let width = self.lines.iter().map(Line::width).max().unwrap_or(0);
        let last = width.saturating_sub(usize::from(self.area.get().width));
        self.left = self.left.saturating_add_signed(by).min(last);
    }

    /// How many columns there were for the text when it was drawn last.
    pub fn width(&self) -> usize {
        self.area.get().width.into()
    }

    pub fn page(&self) -> isize {
        self.area.get().height.max(2) as isize - 1
    }

    /// The index of the line that was drawn on this row of the pane.
    pub fn at_row(&self, row: u16) -> Option<usize> {
        let area = self.area.get();
        let below = row.checked_sub(area.y).filter(|r| *r < area.height)?;
        let line = self.top.get() + usize::from(below);
        (line < self.lines.len()).then_some(line)
    }

    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        let area = area.intersection(buffer.area);
        self.area.set(area);
        let rows = usize::from(area.height);
        let last = self.last_top();
        let mut top = self.top.get().min(last);
        if self.follow.get() {
            top = last;
        }
        if let Some(marked) = &self.marked {
            // The first marked line stays in sight if there are too many.
            top = top.max((marked.end() + 2).saturating_sub(rows)).min(last);
            top = top.min(marked.start().saturating_sub(1));
        }
        self.top.set(top);
        for (row, line) in self.lines.iter().enumerate().skip(top).take(rows) {
            let y = area.y + (row - top) as u16;
            if self.left == 0 {
                buffer.set_line(area.x, y, line, area.width);
            } else {
                let mut x = area.x;
                let mut skip = self.left;
                for span in &line.spans {
                    let text: String = span.content.chars().skip(skip).collect();
                    skip = skip.saturating_sub(span.content.chars().count());
                    let left = usize::from(area.right() - x);
                    (x, _) = buffer.set_stringn(x, y, text, left, line.style.patch(span.style));
                }
            }
            if self.marked.as_ref().is_some_and(|m| m.contains(&row)) {
                buffer.set_style(Rect::new(area.x, y, area.width, 1), Style::new().reversed());
            }
        }
    }
}
