use std::f32::consts::FRAC_PI_2;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color as TextColor, Style};
use rex_block::ratatui::text::Span;
use rex_block::{Picture, Room};

use crate::{Canvas, Color, Theme, scale};

/// Horizontal bars with one entry per row, for amounts per name. Unlike the bars of a
/// [`Chart`](crate::Chart) they leave room for long names. Draw it with
/// [`Ranking::picture`] for the bars and [`Ranking::draw`] for the text, using the same
/// area for both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ranking {
    pub title: String,
    pub theme: Theme,
    /// Names and amounts, in the order to show them. Amounts must not be negative.
    pub entries: Vec<(String, f64)>,
}

/// The rows above the bars: the title and an empty row.
const ABOVE: u16 = 2;
const WIDEST: u16 = 40;

fn width(text: &str) -> u16 {
    Span::raw(text).width().min(1000) as u16
}

fn style(color: Color) -> Style {
    Style::new().fg(TextColor::Rgb(color[0], color[1], color[2]))
}

impl Ranking {
    /// The area of the bars, and the number of rows that fit. The amounts are written to
    /// the right of the bars.
    fn layout(&self, area: Rect) -> Option<Rect> {
        let rows = area.height.saturating_sub(ABOVE);
        let rows = rows.min(self.entries.len().min(1000) as u16);
        let shown = self.entries.iter().take(rows.into());
        let names = shown.clone().map(|e| width(&e.0)).max()?;
        let names = names.min(WIDEST).min(area.width / 2);
        let amounts = shown.map(|e| width(&scale::number(e.1))).max()?;
        let room = area.width.checked_sub(names + amounts + 5)?;
        let bars = Rect::new(area.x + names + 2, area.y + ABOVE, room, rows);
        (!bars.is_empty()).then_some(bars)
    }

    /// The length of each bar, from 0 to 1.
    fn shares(&self) -> impl Iterator<Item = f64> {
        let most = self.entries.iter().map(|e| e.1).fold(0.0, f64::max);
        let most = if most > 0.0 { most } else { 1.0 };
        self.entries
            .iter()
            .map(move |e| (e.1 / most).clamp(0.0, 1.0))
    }

    /// Draws the title, names and amounts. Cells behind the bars stay without a
    /// background, so that the picture is visible.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        let area = area.intersection(buffer.area);
        let surface = self.theme.surface();
        let surface = Style::new().bg(TextColor::Rgb(surface[0], surface[1], surface[2]));
        buffer.set_style(area, surface);
        let text = style(self.theme.text());
        let quiet = style(self.theme.secondary_text());
        let room = area.width.saturating_sub(2).into();
        if area.height > 0 {
            buffer.set_stringn(area.x + 1, area.y, &self.title, room, text.bold());
        }
        let Some(bars) = self.layout(area) else {
            return;
        };
        let names = bars.x - area.x - 2;
        for ((name, amount), y) in self.entries.iter().zip(bars.y..bars.bottom()) {
            let long = width(name) > names;
            let room = usize::from(names - u16::from(long));
            let x = area.x + 1 + names.saturating_sub(width(name));
            let (end, _) = buffer.set_stringn(x, y, name, room, quiet);
            if long {
                buffer.set_string(end, y, "…", quiet);
            }
            // Amounts are aligned, so that their sizes can be compared as well.
            let amount = scale::number(*amount);
            let x = area.right().saturating_sub(width(&amount) + 1);
            buffer.set_string(x, y, amount, text);
        }
        buffer.set_style(bars, Style::reset());
    }

    /// Draws the bars.
    pub fn picture(&self, area: Rect, room: Room) -> Option<Picture> {
        let bars = self.layout(area)?;
        let mut c = Canvas::new(bars, room, self.theme.surface())?;
        let row = c.height() / f32::from(bars.height);
        let thick = (row * 0.6).round();
        let color = self.theme.series()[0];
        for (i, share) in self.shares().take(bars.height.into()).enumerate() {
            if share <= 0.0 {
                continue;
            }
            // Even the smallest amount stays visible.
            let long = (share as f32 * c.width()).max(c.unit());
            let top = (i as f32 * row + (row - thick) / 2.0).round();
            let radius = (4.0 * c.unit()).min(long).min(thick / 2.0);
            let corner = |x: f32, y: f32, from: f32| {
                (0..=6).map(move |step| {
                    let angle = from + FRAC_PI_2 * step as f32 / 6.0;
                    (x + radius * angle.cos(), y + radius * angle.sin())
                })
            };
            let mut points = vec![(0.0, top)];
            points.extend(corner(long - radius, top + radius, -FRAC_PI_2));
            points.extend(corner(long - radius, top + thick - radius, 0.0));
            points.push((0.0, top + thick));
            c.polygon(&points, color, 1.0);
        }
        Some(c.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranking() -> Ranking {
        Ranking {
            title: "Cities".into(),
            entries: [("Oslo", 700.0), ("Bergen", 350.0), ("Nowhere", 0.0)]
                .map(|(name, amount)| (name.to_owned(), amount))
                .to_vec(),
            ..Ranking::default()
        }
    }

    #[test]
    fn bars_are_in_proportion_and_on_their_rows() {
        let area = Rect::new(0, 0, 40, 10);
        let mut buffer = Buffer::empty(area);
        ranking().draw(&mut buffer, area);
        let row = |y: u16| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
        assert_eq!(row(0).trim(), "Cities");
        assert!(row(2).starts_with("    Oslo ") && row(2).ends_with(" 700 "));
        assert!(row(4).starts_with(" Nowhere ") && row(4).ends_with(" 0 "));

        let room = Room {
            columns: 40,
            rows: 10,
            cell_width: 8,
            cell_height: 18,
        };
        let picture = ranking().picture(area, room).unwrap();
        assert_eq!(picture.area, Rect::new(9, 2, 25, 3));
        let blue = Theme::Dark.series()[0];
        let long = |row: usize| {
            let start = (row * 18 + 9) * picture.width as usize * 3;
            let line = &picture.rgb[start..start + picture.width as usize * 3];
            line.as_chunks::<3>()
                .0
                .iter()
                .filter(|c| **c == blue)
                .count()
        };
        assert_eq!(long(0), 200);
        assert!((99..=100).contains(&long(1)), "{}", long(1));
        assert_eq!(long(2), 0);
    }

    #[test]
    fn small_areas_do_not_panic() {
        for (width, height) in [(0, 0), (1, 1), (12, 3), (20, 2), (17, 3)] {
            let area = Rect::new(0, 0, width, height);
            ranking().draw(&mut Buffer::empty(area), area);
            let room = Room {
                columns: width,
                rows: height,
                cell_width: 8,
                cell_height: 18,
            };
            ranking().picture(area, room);
            Ranking::default().picture(area, room);
        }
    }
}
