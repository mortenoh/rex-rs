//! Draws the screen of a game in a pane as pixels, half blocks or text characters.

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Color;
use rex_block::{Picture, Room};
use serde::{Deserialize, Serialize};

/// A frame of video, with three bytes per pixel.
pub struct Screen {
    pub width: usize,
    pub height: usize,
    /// The aspect ratio on a television. Pixels are not necessarily square.
    pub shape: f64,
    pub rgb: Vec<u8>,
}

impl Screen {
    /// Creates a black frame.
    pub fn new(width: usize, height: usize, shape: f64) -> Self {
        Self {
            width,
            height,
            shape,
            rgb: vec![0; width * height * 3],
        }
    }
}

/// How to draw a screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// Real pixels.
    #[default]
    Pixels,
    /// Two colored pixels per character.
    Blocks,
    /// Colored letters.
    Letters,
}

/// From dark to light.
const LETTERS: &[u8] = b" .:-=+*#%@";

impl View {
    /// The next way to draw, for a key that switches through them.
    pub fn next(self) -> Self {
        match self {
            Self::Pixels => Self::Blocks,
            Self::Blocks => Self::Letters,
            Self::Letters => Self::Pixels,
        }
    }
}

/// The largest centered area with the given aspect ratio.
fn place(shape: f64, area: Rect, cell: (u16, u16)) -> Rect {
    let (cw, ch) = (f64::from(cell.0.max(1)), f64::from(cell.1.max(1)));
    let (w, h) = (f64::from(area.width) * cw, f64::from(area.height) * ch);
    let (w, h) = if w / h.max(1.0) > shape {
        (h * shape, h)
    } else {
        (w, w / shape)
    };
    let columns = ((w / cw).round() as u16).min(area.width);
    let rows = ((h / ch).round() as u16).min(area.height);
    Rect::new(
        area.x + (area.width - columns) / 2,
        area.y + (area.height - rows) / 2,
        columns,
        rows,
    )
}

/// The screen as large as fits in the area, for [`View::Pixels`].
pub fn picture(screen: Screen, area: Rect, room: Room) -> Picture {
    let place = place(screen.shape, area, (room.cell_width, room.cell_height));
    let mut p = Picture::new(place, screen.width as u32, screen.height as u32);
    p.rgb = screen.rgb;
    p
}

/// The average color of the part of the screen covered by a cell or half a cell.
fn mean(screen: &Screen, x: usize, y: usize, columns: usize, rows: usize) -> [u8; 3] {
    let (width, height) = (screen.width, screen.height);
    let (left, right) = (x * width / columns, ((x + 1) * width).div_ceil(columns));
    let (top, bottom) = (y * height / rows, ((y + 1) * height).div_ceil(rows));
    let mut sum = [0u32; 3];
    for row in top..bottom {
        let line = &screen.rgb[(row * width + left) * 3..(row * width + right) * 3];
        for color in line.as_chunks::<3>().0 {
            for (s, c) in sum.iter_mut().zip(color) {
                *s += u32::from(*c);
            }
        }
    }
    let count = ((right - left) * (bottom - top)) as u32;
    sum.map(|s| (s / count.max(1)) as u8)
}

/// Draws the screen with characters, for the other views.
pub fn cells(screen: &Screen, area: Rect, view: View, buffer: &mut Buffer) {
    let place = place(screen.shape, area, (1, 2)).intersection(buffer.area);
    let (columns, rows) = (usize::from(place.width), usize::from(place.height));
    let rgb = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
    for y in 0..rows {
        for x in 0..columns {
            let Some(cell) = buffer.cell_mut((place.x + x as u16, place.y + y as u16)) else {
                continue;
            };
            if view == View::Letters {
                let c = mean(screen, x, y, columns, rows);
                let light = (u32::from(c[0]) * 3 + u32::from(c[1]) * 6 + u32::from(c[2])) / 10;
                let letter = LETTERS[light as usize * (LETTERS.len() - 1) / 255];
                cell.set_char(char::from(letter)).set_fg(rgb(c));
            } else {
                cell.set_char('▀')
                    .set_fg(rgb(mean(screen, x, y * 2, columns, rows * 2)))
                    .set_bg(rgb(mean(screen, x, y * 2 + 1, columns, rows * 2)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: f64 = 256.0 * 8.0 / 7.0 / 240.0;

    #[test]
    fn keeps_its_shape_and_stays_inside() {
        let wide = place(SHAPE, Rect::new(0, 0, 200, 30), (8, 16));
        assert_eq!((wide.height, wide.width), (30, 73));
        assert_eq!(wide.x, 63);
        let high = place(SHAPE, Rect::new(0, 0, 40, 100), (8, 16));
        assert_eq!((high.width, high.height), (40, 16));
        assert!(place(SHAPE, Rect::ZERO, (0, 0)).is_empty());
    }

    #[test]
    fn draws_at_every_size() {
        let screen = Screen::new(256, 240, SHAPE);
        for (w, h) in [(1, 1), (7, 3), (300, 200)] {
            let area = Rect::new(0, 0, w, h);
            for view in [View::Blocks, View::Letters] {
                cells(&screen, area, view, &mut Buffer::empty(area));
            }
        }
    }
}
